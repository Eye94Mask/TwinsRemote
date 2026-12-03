mod webrtc_sender;
mod audio_encoder;
mod controller;
mod consts;
mod env;

use anyhow::{anyhow, Result};
use std::collections::HashSet;
use std::io::{Read, Write, BufRead, BufReader};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc, Mutex
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::str::FromStr;
use std::path::PathBuf;

use serde_json::json;

use clap::Parser;
use bytes::Bytes;
use rustls::crypto::ring::default_provider;
use tokio::sync::{broadcast, mpsc};
use tokio::time::sleep;

use rtc::media::Sample;
use webrtc::data_channel::{DataChannel, DataChannelEvent, RTCDataChannelState};

use crate::audio_encoder::AudioEncoder;
use crate::consts::{
    VIDEO_QUEUE_CAPACITY, VIDEO_FRAME_DURATION,
    HOST_JOIN_SECRET_STR,
    SESSION_ID_LEN, HOST_JOIN_SECRET_LEN,
    FROM_HOST, CONFIG_TYPE,
    FORCE_KEYFRAME_TYPE,
    AUDIO_BUFFER,
    CAP_THRESHOLD,
    INPUT_DATACHANNEL_LABEL, CONTROLLER_DATACHANNEL_LABEL,
    DC_PING_TYPE, DC_PONG_TYPE,
    MAX_SUPPORTED_DATA_CHANNELS, MAX_DATA_CHANNEL_MESSAGE_BYTES, MAX_ENCODED_VIDEO_PACKET_BYTES,
    NVENC_CONFIG_QUEUE_CAPACITY, NVENC_COMMAND_QUEUE_CAPACITY, AUDIO_COMMAND_QUEUE_CAPACITY,
    MICROPHONE_QUEUE_CAPACITY, AUTO_ADJUST_HIGHER_MIN_INTERVAL_MS, AUTO_ADJUST_LOWER_MIN_INTERVAL_MS, FORCE_KEYFRAME_MIN_INTERVAL_MS,
    CONTROLLER_DATA_LEN1, CONTROLLER_DATA_LEN2, CONTROLLER_SEQ,
    RUMBLE_DURATION_MS, RUMBLE_TYPE,
    CONTROLLER_ALLOWED,
    AUTO_ADJUST_MODE, AUTO_ADJUST_HIGHER_QUALITY, AUTO_ADJUST_LOWER_QUALITY,
    CHANGE_STREAM_COMMAND, SET_PRESET_COMMAND,
    AUDIO_PID_COMMAND, AUDIO_STOP_COMMAND, AUDIO_SYSTEM_COMMAND,
    QUIT_COMMAND, COMMAND_HELPER
};
use crate::env::IceConfig;
use crate::controller::{
    Controller, GamepadState,
    PsRumbleState, XboxRumbleState,
    VirtualPadType, ControllerKind
};
use crate::webrtc_sender::{
    WebRtcPeerState,
    AllowedInput, StreamPolicy, WebRtcSender
};

// Diagnostic metadata for one encoded video packet.
struct QueuedVideoPacket {
    data: Vec<u8>,
    // Time immediately before blocking_send. The measured age at recv includes
    // both producer backpressure and time spent in the channel queue.
    created_at: Instant
}

#[derive(Default)]
struct VideoPipelineMetrics {
    packets_read: AtomicU64,
    queue_full_hits: AtomicU64,
    send_attempts: AtomicU64,
    send_block_us_total: AtomicU64,
    send_block_us_max: AtomicU64,
    writer_received: AtomicU64,
    reader_to_writer_us_total: AtomicU64,
    reader_to_writer_us_max: AtomicU64,
    write_attempts: AtomicU64,
    write_sample_us_total: AtomicU64,
    write_sample_us_max: AtomicU64,
    write_errors: AtomicU64
}

fn record_duration_us(total: &AtomicU64, max: &AtomicU64, elapsed: Duration) {
    let elapsed_us = elapsed.as_micros().min(u64::MAX as u128) as u64;
    total.fetch_add(elapsed_us, Ordering::Relaxed);
    max.fetch_max(elapsed_us, Ordering::Relaxed);
}

#[derive(Parser, Debug)]
#[command(author, version, about)]
struct Args {
    #[arg(long, default_value = "balanced")]
    mode: String,

    #[arg(long)]
    session: String,

    #[arg(long)]
    allowed: String,

    #[arg(long)]
    screen: String
}

#[derive(Debug, Clone)]
enum NvencCommand {
    ForceIdr,
    ApplyStreamPolicy(StreamPolicy),
    AutoAdjustLower,
    AutoAdjustHigher,
    RestorePreset,
    ChangeStream(String, String)
}

#[derive(Debug, PartialEq)]
struct ModeChanger {
    screen: String,
    mode: String
}

#[derive(Debug, PartialEq, Eq)]
struct ParseModeChangerError;

impl FromStr for ModeChanger {
    type Err = ParseModeChangerError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (screen, mode) = s
            .trim()
            .split_once(' ')
            .ok_or(ParseModeChangerError{})?;
        let screen = screen.trim();
        let mode = mode.trim();

        if screen.is_empty()
            || mode.is_empty()
            || screen.chars().any(char::is_control)
            || mode.chars().any(char::is_control)
        {
            return Err(ParseModeChangerError{});
        }

        Ok(Self {
            screen: screen.to_string(),
            mode: mode.to_string()
        })
    }
}

#[derive(Debug, PartialEq)]
struct CfgSend {
    bps: u32,
    fps: u32
}

#[derive(Debug, PartialEq, Eq)]
struct ParseCfgSendError;

impl FromStr for CfgSend {
    type Err = ParseCfgSendError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut parts = s.split_whitespace();
        let bitrate = parts
            .next()
            .ok_or(ParseCfgSendError{})?
            .parse::<u32>()
            .map_err(|_| ParseCfgSendError{})?;
        let fps = parts
            .next()
            .ok_or(ParseCfgSendError{})?
            .parse::<u32>()
            .map_err(|_| ParseCfgSendError{})?;

        if parts.next().is_none() || bitrate == 0 || !(1..=240).contains(&fps) {
            return Err(ParseCfgSendError{});
        }

        Ok(Self {
            bps: bitrate,
            fps
        })
    }
}

struct AudioHelper {
    child: Child,
    stdout: ChildStdout
}

enum AudioCommand {
    UsePid(u32),
    UseSystemMix,
    Stop
}

#[tokio::main]
async fn main() -> Result<()> {
    default_provider()
        .install_default()
        .expect("install rustls crypto provider");
    
    let args = Args::parse();
    
    let preset = args.mode;

    let session_id = args.session;
    validate_session_id(&session_id)?;

    // The one-time secret is supplied through the environment rather thsn a CLI
    // argument, so it is not exposed in ordinary process command-line listings
    let host_join_secret = std::env::var(HOST_JOIN_SECRET_STR)
        .map_err(|_| anyhow!("{} is not set", HOST_JOIN_SECRET_STR))?;
    if host_join_secret.len() != HOST_JOIN_SECRET_LEN || !host_join_secret.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(anyhow!("{} has an invalid format", HOST_JOIN_SECRET_STR));
    }

    let allowed_input = args.allowed;
    let screen = args.screen;

    let preset_for_nvenc_thread = preset.clone();

    println!("[STATE] HOST_STARTING");
    println!("[INFO] Starting Remote Play Host");
    println!("[INFO] mode={}", preset);
    println!("[INFO] screen={}", screen);

    let allowed = AllowedInput::new(&allowed_input);

    // -------------------------------
    // Auto Adjust
    // -------------------------------
    let auto_adjust = Arc::new(Mutex::new(&preset_for_nvenc_thread == AUTO_ADJUST_MODE));

    let (audio_cmd_tx, audio_cmd_rx) = std::sync::mpsc::sync_channel::<AudioCommand>(AUDIO_COMMAND_QUEUE_CAPACITY);
    let (quit_tx, quit_rx) = std::sync::mpsc::channel::<()>();
    let (nvenc_cmd_tx, nvenc_cmd_rx) = std::sync::mpsc::sync_channel::<NvencCommand>(NVENC_COMMAND_QUEUE_CAPACITY);
    spawn_stdin_router(audio_cmd_tx.clone(), nvenc_cmd_tx.clone(), quit_tx, Arc::clone(&auto_adjust));

    // Consume the one-time join secret first. The resulting session-bound Host Token
    // authenticates both /webrtc-config and all subsequent signaling requests.
    println!("[INFO] joining signaling session");
    let host_token = WebRtcSender::join_session(&session_id, &host_join_secret).await?;
    println!("[INFO] signaling session joined");
    drop(host_join_secret);

    println!("[INFO] fetching IceConfig from server");
    let ice = IceConfig::fetch_from_server(&session_id, &host_token).await?;
    println!("[INFO] IceConfig fetched");

    // The main task receives them here and polls each channel's event stream separately
    let (data_channel_tx, mut data_channel_rx) = mpsc::channel::<Arc<dyn DataChannel>>(MAX_SUPPORTED_DATA_CHANNELS);
    let ice_connected = Arc::new(AtomicBool::new(false));
    let peer_state = Arc::new(Mutex::new(WebRtcPeerState::default()));

    let webrtc = WebRtcSender::new(
        ice.clone(),
        &session_id,
        &host_token,
        data_channel_tx,
        ice_connected.clone(),
        peer_state.clone()
    )
    .await?;
    let webrtc_clone = webrtc.clone();

    // -------------------------------
    // Controller / Rumble
    // -------------------------------
    let (xbox_rumble_rx_tx, xbox_rumble_rx_std) = std::sync::mpsc::channel::<XboxRumbleState>();
    let (ps_rumble_rx_tx, ps_rumble_rx_std) = std::sync::mpsc::channel::<PsRumbleState>();
    
    let result_xbox_controller_raw = Controller::new(
        VirtualPadType::Xbox360,
        Some(xbox_rumble_rx_tx),
        None
    );
    let result_ps_controller_raw = Controller::new(
        VirtualPadType::DualShock4,
        None,
        Some(ps_rumble_rx_tx)
    );

    let mut xbox_controller_raw: Controller;
    let mut ps_controller_raw: Controller;

    match result_xbox_controller_raw {
        Ok(c) => {
            xbox_controller_raw = c;
        }
        Err(e) => {
            eprintln!("[HOST] failed to initialize xbox controller: {:?}", e);
            xbox_controller_raw = Controller{ client: None, pad_type:VirtualPadType::Xbox360, kind: ControllerKind::Failed };
        }
    }

    match result_ps_controller_raw {
        Ok(c) => {
            ps_controller_raw = c;
        }
        Err(e) => {
            eprintln!("[HOST] failed to initialize ps controller: {:?}", e);
            ps_controller_raw = Controller{ client: None, pad_type:VirtualPadType::DualShock4, kind: ControllerKind::Failed };
        }
    }
    
    let xbox_controller = Arc::new(Mutex::new(xbox_controller_raw));
    let ps_controller = Arc::new(Mutex::new(ps_controller_raw));

    // If you set it to `broadcast`, you can resubscribe when the DataChannel reconnects
    let (xbox_rumble_tx, _) = broadcast::channel::<XboxRumbleState>(32);
    let (ps_rumble_tx, _) = broadcast::channel::<PsRumbleState>(32);
    let xbox_rumble_tx_bridge = xbox_rumble_tx.clone();
    let ps_rumble_tx_bridge = ps_rumble_tx.clone();

    // Drain each ViGEm notification stream independently
    // A blocking recv on the Xbox channel must not prevent the DS4 channel from being serviced
    std::thread::spawn(move || {
        while let Ok(rumble) = xbox_rumble_rx_std.recv() {
            let _ = xbox_rumble_tx_bridge.send(rumble);
        }
    });

    std::thread::spawn(move || {
        while let Ok(rumble) = ps_rumble_rx_std.recv() {
            let _ = ps_rumble_tx_bridge.send(rumble);
        }
    });

    let nvenc_exe = companion_exe_path("NvEnc.exe")?;
    println!("[INFO] launching NvEnc.exe preset={}", preset_for_nvenc_thread);
    let mut child = Command::new(&nvenc_exe)
        .arg(&preset_for_nvenc_thread)
        .arg(&screen)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| anyhow!("failed to start NvEnc.exe at {:?}: {:?}", nvenc_exe, e))?;

    println!("[INFO] NvEnc started");

    let mut nvenc_stdin = child.stdin.take().expect("failed to take nvenc stdin");
    let nvenc_stdout = child.stdout.take().expect("failed to take nvenc stdout");
    let nvenc_errout = child.stderr.take().expect("failed to take nvenc stderr");

    let (nvenc_err_tx, nvenc_err_rx) = tokio::sync::mpsc::channel::<String>(NVENC_CONFIG_QUEUE_CAPACITY);
    let nvenc_err_rx = Arc::new(tokio::sync::Mutex::new(nvenc_err_rx));

    let last_nvenc_packet_at = Arc::new(AtomicU64::new(now_millis()));
    let last_video_sample_at = Arc::new(AtomicU64::new(now_millis()));
    let video_watchdog_fired = Arc::new(AtomicBool::new(false));

    // Keep Sample.duration aligned with the encoder's currently reported FPS.
    // VIDEO_FRAME_DURATION is only the startup fallback until NvEnc.exe reports its mode.
    let video_frame_duration_us = Arc::new(AtomicU64::new(
        VIDEO_FRAME_DURATION.as_micros().min(u64::MAX as u128) as u64
    ));

    // -------------------------------
    // NvEnc COMMAND THREAD
    // -------------------------------
    std::thread::spawn(move || {
        while let Ok(cmd) = nvenc_cmd_rx.recv() {
            let line = match cmd {
                NvencCommand::ForceIdr => "force_idr\n".to_string(),
                NvencCommand::ChangeStream(new_screen, new_mode) => format!("{}{} {}\n", CHANGE_STREAM_COMMAND, new_screen, new_mode),
                NvencCommand::AutoAdjustHigher => AUTO_ADJUST_HIGHER_QUALITY.to_owned() + &"\n".to_string(),
                NvencCommand::AutoAdjustLower => AUTO_ADJUST_LOWER_QUALITY.to_owned() + &"\n".to_string(),

                NvencCommand::ApplyStreamPolicy(policy) => {
                    match policy.cap {
                        Some(cap) => format!(
                            "set_config {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
                            cap.width,
                            cap.height,
                            cap.fps,
                            cap.average_bitrate,
                            cap.max_bitrate,
                            cap.vbv_buffer_size,
                            cap.vbv_initial_delay,
                            cap.gop_length,
                            cap.idr_period,
                            cap.repeat_sps_pps as u32,
                            cap.output_aud as u32,
                            cap.max_ref_frames,
                            cap.profile_guid,
                            cap.preset_guid,
                            cap.tuning_info,
                            cap.enable_lookahead as u32,
                            cap.lookahead_depth,
                            cap.disable_iadapt as u32,
                            cap.disable_badapt as u32
                        ),
                        None => {
                            format!("{}{}\n", SET_PRESET_COMMAND, preset)
                        }
                    }
                },
                NvencCommand::RestorePreset => format!("{}{}\n", SET_PRESET_COMMAND, preset_for_nvenc_thread)
            };

            if let Err(e) = nvenc_stdin.write_all(line.as_bytes()) {
                eprintln!("[HOST] nvenc stdin write failed: {:?}", e);
                break;
            }
            if let Err(e) = nvenc_stdin.flush() {
                eprintln!("[HOST] nvenc stdin flush failed: {:?}", e);
                break;
            }
        }
    });

    // -------------------------------
    // CONFIG SEND THREAD
    // -------------------------------
    let video_frame_duration_us_reader = video_frame_duration_us.clone();
    std::thread::spawn(move || {
        let reader = BufReader::new(nvenc_errout);

        for line in reader.lines() {
            match line {
                Ok(line) => {
                    // NvEnc mode logs include strings such as "@30fps" or "@60fps".
                    // Update Sample.duration whenever the active encoder mode changes.
                    if let Some(fps) = extract_fps_from_nvenc_log(&line) {
                        let duration_us = (1_000_000u64 + fps / 2) / fps;
                        let previous_us = video_frame_duration_us_reader
                            .swap(duration_us.max(1), Ordering::Relaxed);

                        if previous_us != duration_us {
                            eprintln!(
                                "[VIDEO TIMING] encoder_fps={} sample_duration_us={} (previous={}us)",
                                fps,
                                duration_us,
                                previous_us
                            );
                        }
                    }

                    // Only bridge the one log record consumed by the config sender
                    // All other diagnostic output remains in the host log and is not queued
                    if line.starts_with("[DC_SEND] CFG CHANGED ") {
                        println!("{}", line);
                        match nvenc_err_tx.try_send(line) {
                            Ok(()) => {}
                            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                                eprintln!("[HOST] config notification queue full; dropping update");
                            }
                            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                                eprintln!("[HOST] NvEnc config receiver closed");
                                break;
                            }
                        }
                    } else {
                        println!("{}", line);
                    }
                }
                Err(e) => {
                    eprintln!("[HOST] NvEnc stderr read failed: {:?}", e);
                    break;
                }
            }
        }

        eprintln!("[HOST] NvEnc stderr reader existed");
    });

    // -------------------------------
    // AUDIO THREAD
    // -------------------------------
    let audio_sender = webrtc.clone();

    let (tx_audio, mut rx_audio) = tokio::sync::mpsc::channel::<Sample>(AUDIO_BUFFER);
    let tx_audio_clone = tx_audio.clone();

    std::thread::spawn(move || {
        let mut helper: Option<AudioHelper> = None;
        let mut audio_encoder = AudioEncoder::new();

        loop {
            while let Ok(cmd) = audio_cmd_rx.try_recv() {
                if let Some(mut old) = helper.take() {
                    let _ = old.child.kill();
                    let _ = old.child.wait();
                }

                helper = match cmd {
                    AudioCommand::UsePid(pid) => match spawn_audio_helper(pid) {
                        Ok(h) => {
                            println!("[AUDIO] helper started for pid={}", pid);
                            println!("[STATE] AUDIO_PID");
                            Some(h)
                        }
                        Err(e) => {
                            eprintln!("[AUDIO] failed to start helper: {:?}", e);
                            println!("[STATE] AUDIO_ERROR");
                            None
                        }
                    },
                    AudioCommand::UseSystemMix => match spawn_system_mix_helper() {
                        Ok(h) => {
                            println!("[AUDIO] system mix helper started.");
                            println!("[STATE] AUDIO_SYSTEM");
                            Some(h)
                        }
                        Err(e) => {
                            eprintln!("[AUDIO] failed to start system mix helper: {:?}", e);
                            println!("[STATE] AUDIO_ERROR");
                            None
                        }
                    },
                    AudioCommand::Stop => {
                        println!("[STATE] AUDIO_OFF");
                        None
                    }
                };
            }

            let Some(h) = helper.as_mut() else {
                std::thread::sleep(std::time::Duration::from_millis(10));
                continue;
            };

            match read_exact_pcm_20ms(&mut h.stdout) {
                Ok(pcm) => {
                    let opus = audio_encoder.encode(&pcm);

                    let timestamp = Instant::now();
                    let sample = Sample {
                        data: Bytes::from(opus),
                        timestamp,
                        duration: Duration::from_millis(20),
                        ..Sample::new(timestamp)
                    };

                    if tx_audio_clone.blocking_send(sample).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    eprintln!("[AUDIO] helper read failed: {:?}", e);

                    if let Some(mut old) = helper.take() {
                        let _ = old.child.kill();
                        let _ = old.child.wait();
                    }

                    println!("[STATE] AUDIO_ERROR");
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    });

    let ice_connected_for_audio = ice_connected.clone();
    tokio::spawn(async move {
        while !ice_connected_for_audio.load(Ordering::Acquire) {
            sleep(Duration::from_millis(10)).await;
        }

        while let Some(sample) = rx_audio.recv().await {
            if audio_sender.write_audio_sample(&sample).await.is_err() {
                // Drop the frame and continue; the connection may be recovering.
            }
        }
    });

    // -------------------------------
    // DataChannel
    // -------------------------------
    let current_controller = Arc::new(Mutex::new(VirtualPadType::Xbox360));
    let last_gamepad_seq = Arc::new(AtomicU32::new(0));
    let last_force_keyframe_at = Arc::new(AtomicU64::new(0));
    let last_auto_adjust_higher_at = Arc::new(AtomicU64::new(0));
    let last_auto_adjust_lower_at = Arc::new(AtomicU64::new(0));
    let active_data_channel_labels = Arc::new(Mutex::new(HashSet::<String>::new()));

    let peer_state_for_dc = peer_state.clone();
    let current_controller_for_dc = current_controller.clone();
    let last_gamepad_seq_for_dc = last_gamepad_seq.clone();
    let last_force_keyframe_at_for_dc = last_force_keyframe_at.clone();
    let last_auto_adjust_higher_at_for_dc = last_auto_adjust_higher_at.clone();
    let last_auto_adjust_lower_at_for_dc = last_auto_adjust_lower_at.clone();
    let active_data_channel_labels_for_dc = active_data_channel_labels.clone();
    let xbox_controller_for_dc = xbox_controller.clone();
    let ps_controller_for_dc = ps_controller.clone();
    let auto_adjust_for_dc = auto_adjust.clone();
    let nvenc_cmd_tx_for_dc = nvenc_cmd_tx.clone();
    let xbox_rumble_tx_for_dc = xbox_rumble_tx.clone();
    let ps_rumble_tx_for_dc = ps_rumble_tx.clone();
    let nvenc_err_rx_for_dc = nvenc_err_rx.clone();
    let allowed_input_for_dc = allowed_input.clone();

    tokio::spawn(async move {
        while let Some(dc) = data_channel_rx.recv().await {
            let peer_state = peer_state_for_dc.clone();
            let current_controller = current_controller_for_dc.clone();
            let last_gamepad_seq = last_gamepad_seq_for_dc.clone();
            let last_force_keyframe_at = last_force_keyframe_at_for_dc.clone();
            let last_auto_adjust_higher_at = last_auto_adjust_higher_at_for_dc.clone();
            let last_auto_adjust_lower_at = last_auto_adjust_lower_at_for_dc.clone();
            let active_data_channel_labels = active_data_channel_labels_for_dc.clone();
            let xbox_controller = xbox_controller_for_dc.clone();
            let ps_controller = ps_controller_for_dc.clone();
            let auto_adjust = auto_adjust_for_dc.clone();
            let nvenc_cmd_tx = nvenc_cmd_tx_for_dc.clone();
            let xbox_rumble_tx = xbox_rumble_tx_for_dc.clone();
            let ps_rumble_tx = ps_rumble_tx_for_dc.clone();
            let nvenc_err_rx = nvenc_err_rx_for_dc.clone();
            let allowed_input = allowed_input_for_dc.clone();

            let label = match dc.label().await {
                Ok(label) => label,
                Err(e) => {
                    eprintln!("[HOST] rejecting DataChannel with unreadable label: {:?}", e);
                    let _ = dc.close().await;
                    continue;
                }
            };

            if !is_supported_data_channel_label(&label) {
                eprintln!("[HOST] rejecting unsupported DataChannel (label length={})", label.len());
                let _ = dc.close().await;
                continue;
            }

            let accepted = match active_data_channel_labels.lock() {
                Ok(mut active) => {
                    active.len() < MAX_SUPPORTED_DATA_CHANNELS && active.insert(label.clone())
                }
                Err(_) => false
            };

            if !accepted {
                eprintln!("[HOST] rejecting duplicate or excess DataChannel: {}", label);
                let _ = dc.close().await;
                continue;
            }

            tokio::spawn(async move {
                handle_data_channel(
                    dc,
                    label,
                    active_data_channel_labels,
                    peer_state,
                    current_controller,
                    last_gamepad_seq,
                    last_force_keyframe_at,
                    last_auto_adjust_higher_at,
                    last_auto_adjust_lower_at,
                    xbox_controller,
                    ps_controller,
                    auto_adjust,
                    nvenc_cmd_tx,
                    xbox_rumble_tx,
                    ps_rumble_tx,
                    nvenc_err_rx,
                    allowed_input
                )
                .await;
            });
        }
    });

    // -------------------------------
    // VIDEO READER THREAD + PIPELINE DIAGNOSTICS
    // -------------------------------
    let (tx_video, mut rx_video) = mpsc::channel::<QueuedVideoPacket>(VIDEO_QUEUE_CAPACITY);
    let last_nvenc_packet_at_reader = last_nvenc_packet_at.clone();
    let video_pipeline_metrics = Arc::new(VideoPipelineMetrics::default());
    let metrics_reader = video_pipeline_metrics.clone();

    std::thread::spawn(move || {
        let mut stdout = nvenc_stdout;

        loop {
            match read_packet(&mut stdout) {
                Ok(packet) => {
                    last_nvenc_packet_at_reader.store(now_millis(), Ordering::Relaxed);
                    metrics_reader.packets_read.fetch_add(1, Ordering::Relaxed);

                    if tx_video.capacity() == 0 {
                        metrics_reader.queue_full_hits.fetch_add(1, Ordering::Relaxed);
                    }

                    let send_started = Instant::now();
                    let queued_packet = QueuedVideoPacket {
                        data: packet,
                        created_at: Instant::now(),
                    };
                    let send_result = tx_video.blocking_send(queued_packet);
                    record_duration_us(
                        &metrics_reader.send_block_us_total,
                        &metrics_reader.send_block_us_max,
                        send_started.elapsed(),
                    );
                    metrics_reader.send_attempts.fetch_add(1, Ordering::Relaxed);

                    if send_result.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("video pipe closed/read error: {:?}", e);
                    break;
                }
            }
        }
    });

    let video_sender = webrtc_clone.clone();
    let last_video_sample_at_writer = last_video_sample_at.clone();
    let metrics_writer = video_pipeline_metrics.clone();
    let video_frame_duration_us_writer = video_frame_duration_us.clone();

    let ice_connected_for_video = ice_connected.clone();
    tokio::spawn(async move {
        while let Some(queued_packet) = rx_video.recv().await {
            // Drain and discard pre-connection frames so the bounded queue does not
            // accumulate stale video while the browser offer/ICE handshake completes
            if !ice_connected_for_video.load(Ordering::Acquire) {
                last_video_sample_at_writer.store(now_millis(), Ordering::Relaxed);
                continue;
            }

            record_duration_us(
                &metrics_writer.reader_to_writer_us_total,
                &metrics_writer.reader_to_writer_us_max,
                queued_packet.created_at.elapsed()
            );
            metrics_writer.writer_received.fetch_add(1, Ordering::Relaxed);

            let frame = queued_packet.data;
            let filtered = rebuild_annexb_without_aud(&frame);

            let duration_us = video_frame_duration_us_writer
                .load(Ordering::Relaxed)
                .max(1);

            let timestamp = queued_packet.created_at;
            let sample = Sample {
                data: Bytes::from(filtered),
                timestamp,
                duration: Duration::from_micros(duration_us),
                ..Sample::new(timestamp)
            };

            let write_started = Instant::now();
            let write_result = video_sender.write_video_sample(&sample).await;
            record_duration_us(
                &metrics_writer.write_sample_us_total,
                &metrics_writer.write_sample_us_max,
                write_started.elapsed()
            );
            metrics_writer.write_attempts.fetch_add(1, Ordering::Relaxed);

            if let Err(e) = write_result {
                metrics_writer.write_errors.fetch_add(1, Ordering::Relaxed);
                eprintln!("video write_sample failed: {:?}", e);
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }

            last_video_sample_at_writer.store(now_millis(), Ordering::Relaxed);
        }
    });

    // Print one-second windows so diagnostics do not spam the log per frame.
    let metrics_logger = video_pipeline_metrics.clone();
    tokio::spawn(async move {
        loop {
            sleep(Duration::from_secs(1)).await;

            let packets_read = metrics_logger.packets_read.swap(0, Ordering::Relaxed);
            let queue_full_hits = metrics_logger.queue_full_hits.swap(0, Ordering::Relaxed);
            let send_attempts = metrics_logger.send_attempts.swap(0, Ordering::Relaxed);
            let send_block_total = metrics_logger.send_block_us_total.swap(0, Ordering::Relaxed);
            let send_block_max = metrics_logger.send_block_us_max.swap(0, Ordering::Relaxed);
            let writer_received = metrics_logger.writer_received.swap(0, Ordering::Relaxed);
            let handoff_total = metrics_logger.reader_to_writer_us_total.swap(0, Ordering::Relaxed);
            let handoff_max = metrics_logger.reader_to_writer_us_max.swap(0, Ordering::Relaxed);
            let write_attempts = metrics_logger.write_attempts.swap(0, Ordering::Relaxed);
            let write_total = metrics_logger.write_sample_us_total.swap(0, Ordering::Relaxed);
            let write_max = metrics_logger.write_sample_us_max.swap(0, Ordering::Relaxed);
            let write_errors = metrics_logger.write_errors.swap(0, Ordering::Relaxed);

            if packets_read > 0 || writer_received > 0 || write_attempts > 0 {
                let send_avg_ms = if send_attempts > 0 {
                    send_block_total as f64 / send_attempts as f64 / 1000.0
                } else { 0.0 };
                let handoff_avg_ms = if writer_received > 0 {
                    handoff_total as f64 / writer_received as f64 / 1000.0
                } else { 0.0 };
                let write_avg_ms = if write_attempts > 0 {
                    write_total as f64 / write_attempts as f64 / 1000.0
                } else { 0.0 };

                // eprintln!(
                //     "[VIDEO PIPE] read={} recv={} write={} errors={} queue_full={} \
                //     reader_to_writer_ms(avg/max)={:.2}/{:.2} \
                //     blocking_send_ms(avg/max)={:.2}/{:.2} \
                //     write_sample_ms(avg/max)={:.2}/{:.2}",
                //     packets_read,
                //     writer_received,
                //     write_attempts,
                //     write_errors,
                //     queue_full_hits,
                //     handoff_avg_ms,
                //     handoff_max as f64 / 1000.0,
                //     send_avg_ms,
                //     send_block_max as f64 / 1000.0,
                //     write_avg_ms,
                //     write_max as f64 / 1000.0,
                // );
            }
        }
    });

    // -------------------------------
    // WATCHDOG TASK
    // -------------------------------
    let last_nvenc_packet_at_wd = last_nvenc_packet_at.clone();
    let last_video_sample_at_wd = last_video_sample_at.clone();
    let video_watchdog_fired_wd = video_watchdog_fired.clone();
    let nvenc_cmd_tx_wd = nvenc_cmd_tx.clone();

    tokio::spawn(async move {
        loop {
            sleep(Duration::from_millis(1000)).await;

            let now = now_millis();
            let packet_age = now.saturating_sub(last_nvenc_packet_at_wd.load(Ordering::Relaxed));
            let sample_age = now.saturating_sub(last_video_sample_at_wd.load(Ordering::Relaxed));

            if (packet_age > 3000 || sample_age > 3000)
                && !video_watchdog_fired_wd.swap(true, Ordering::SeqCst)
            {
                let _ = nvenc_cmd_tx_wd.try_send(NvencCommand::ForceIdr);
                eprintln!(
                    "[VIDEO WATCHDOG] STALL DETECTED packet_age={}ms sample_age={}ms",
                    packet_age, sample_age
                );
            }

            if packet_age < 500 && sample_age < 500 {
                video_watchdog_fired_wd.store(false, Ordering::SeqCst);
            }
        }
    });

    // Offer / Answer Auto Exchange
    println!("[HOST] WAITING_FOR_OFFER");
    let offer_json = loop {
        match webrtc.fetch_offer().await {
            Ok(Some(offer)) => break offer,
            Ok(None) => {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(e) => {
                eprintln!("[HOST] fetch_offer error: {:?}", e);
                tokio::time::sleep(Duration::from_millis(1000)).await;
            }
        }
    };
    let initial_offer_json = offer_json.clone();

    println!("[STATE] OFFER_RECEIVED");

    // Apply Offer
    webrtc.set_remote_offer(&offer_json).await?;
    println!("[STATE] REMOTE_OFFER_SET");

    // Generate Answer
    let answer = webrtc.create_and_set_local_answer().await?;
    println!("[STATE] LOCAL_ANSWER_CREATED");

    // Send Answer
    webrtc.post_answer(&answer).await?;
    println!("[STATE] ANSWER_POSTED");

    // Start ICE Polling
    webrtc.start_client_candidate_polling().await;

    // Send Allowed Input
    let _ = webrtc.post_allowed_input(&allowed).await;
    println!("[STATE] ALLOWED_INPUT_POSTED");

    println!("[STATE] ICE_WAITING");

    while !ice_connected.load(Ordering::Acquire) {
        if quit_rx.try_recv().is_ok() {
            println!("[STATE] EXITING");
            return Ok(());
        }
        sleep(Duration::from_millis(100)).await;
    }

    println!("[STATE] HOST_READY");

    // -------------------------------
    // Check Offer Constantly
    // -------------------------------
    let webrtc_renegotiate = webrtc.clone();
    tokio::spawn(async move {
        let mut last_offer: Option<String> = Some(initial_offer_json);

        loop {
            match webrtc_renegotiate.fetch_offer().await {
                Ok(Some(offer_json)) => {
                    if last_offer.as_ref() == Some(&offer_json) {
                        sleep(Duration::from_millis(500)).await;
                        continue;
                    }

                    println!("[HOST] RENEGOTIATION_OFFER_RECEIVED");

                    match async {
                        webrtc_renegotiate.set_remote_offer(&offer_json).await?;

                        let answer = webrtc_renegotiate
                            .create_and_set_local_answer()
                            .await?;

                        webrtc_renegotiate.post_answer(&answer).await?;

                        Ok::<(), anyhow::Error>(())
                    }
                    .await
                    {
                        Ok(()) => {
                            println!("[HOST] RENEGOTIATION_ANSWER_POSTED");
                            last_offer = Some(offer_json);
                        }
                        Err(e) => {
                            eprintln!("[HOST] renegotiation failed: {:?}", e);
                        }
                    }
                }

                Ok(None) => {}

                Err(e) => {
                    eprintln!("[HOST] renegotiation fetch_offer error: {:?}", e);
                }
            }

            sleep(Duration::from_millis(500)).await;
        }
    });

    // -------------------------------
    // Stream Policy
    // -------------------------------
    let nvenc_cmd_tx_policy = nvenc_cmd_tx.clone();
    let webrtc_policy = webrtc.clone();
    
    tokio::spawn(async move {
        let mut capped = false;
        let mut direct_streak = 0u32;

        loop {
            match webrtc_policy.fetch_stream_policy().await {
                Ok(Some(policy)) => {
                    match policy.mode.as_str() {
                        "relay" => {
                            direct_streak = 0;

                            if !capped {
                                println!("[STREAM_POLICY] relay detected: apply cap");
                                let _ = nvenc_cmd_tx_policy
                                    .send(NvencCommand::ApplyStreamPolicy(policy));
                                capped = true;
                            }
                        }

                        "direct" => {
                            if capped {
                                direct_streak += 1;

                                if direct_streak >= CAP_THRESHOLD {
                                    println!("[STREAM_POLICY] direct stable: restore preset");
                                    let _ = nvenc_cmd_tx_policy
                                        .send(NvencCommand::RestorePreset);

                                    capped = false;
                                    direct_streak = 0;
                                }
                            }
                        }

                        other => {
                            eprintln!("[STREAM_POLICY] unknown mode: {}", other);
                        }
                    }
                }

                Ok(None) => {}

                Err(e) => {
                    eprintln!("[STREAM_POLICY] fetch failed: {:?}", e);
                }
            }

            sleep(Duration::from_secs(1)).await;
        }
    });

    loop {
        if quit_rx.try_recv().is_ok() {
            println!("[STATE] EXITING");
            break;
        }
        sleep(Duration::from_secs(200)).await;
    }

    Ok(())
}

async fn data_channel_is_open(dc: &Arc<dyn DataChannel>) -> bool {
    matches!(dc.ready_state().await, Ok(RTCDataChannelState::Open))
}

async fn handle_data_channel(
    dc: Arc<dyn DataChannel>,
    label: String,
    active_data_channel_labels: Arc<Mutex<HashSet<String>>>,
    peer_state: Arc<Mutex<WebRtcPeerState>>,
    current_controller: Arc<Mutex<VirtualPadType>>,
    last_gamepad_seq: Arc<AtomicU32>,
    last_force_keyframe_at: Arc<AtomicU64>,
    last_auto_adjust_higher_at: Arc<AtomicU64>,
    last_auto_adjust_lower_at: Arc<AtomicU64>,
    xbox_controller: Arc<Mutex<Controller>>,
    ps_controller: Arc<Mutex<Controller>>,
    auto_adjust: Arc<Mutex<bool>>,
    nvenc_cmd_tx: std::sync::mpsc::SyncSender<NvencCommand>,
    xbox_rumble_tx: broadcast::Sender<XboxRumbleState>,
    ps_rumble_tx: broadcast::Sender<PsRumbleState>,
    nvenc_err_rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<String>>>,
    allowed_input: String
) {
    while let Some(event) = dc.poll().await {
        match event {
            DataChannelEvent::OnOpen => {
                println!("[HOST] DataChannel OPEN: {}", label);
                log_pc_state("DataChannel OPEN", &peer_state, &dc).await;

                // Ping is sent on each opened channel
                let dc_ping = dc.clone();
                tokio::spawn(async move {
                    loop {
                        sleep(Duration::from_millis(10_000)).await;
                        if !data_channel_is_open(&dc_ping).await {
                            break;
                        }

                        let ping = json!({
                            "type": DC_PING_TYPE,
                            "t": now_millis(),
                            "from": FROM_HOST
                        })
                        .to_string();

                        if let Err(e) = dc_ping.send_text(&ping).await {
                            eprintln!("[HOST] failed to send {}: {:?}", DC_PING_TYPE, e);
                        }
                    }
                });

                if label == INPUT_DATACHANNEL_LABEL {
                    spawn_config_sender(dc.clone(), nvenc_err_rx.clone());
                }

                if label == CONTROLLER_DATACHANNEL_LABEL {
                    spawn_rumble_sender(
                        dc.clone(),
                        current_controller.clone(),
                        xbox_rumble_tx.clone(),
                        ps_rumble_tx.clone()
                    );
                }
            }
            DataChannelEvent::OnMessage(message) => {
                handle_data_channel_message(
                    &label,
                    message.data.as_ref(),
                    &dc,
                    &current_controller,
                    &last_gamepad_seq,
                    &last_force_keyframe_at,
                    &last_auto_adjust_higher_at,
                    &last_auto_adjust_lower_at,
                    &xbox_controller,
                    &ps_controller,
                    &auto_adjust,
                    &nvenc_cmd_tx,
                    &allowed_input
                )
                .await;
            }
            DataChannelEvent::OnClose => {
                println!("[HOST] DataChannel CLOSED: {}", label);
                log_pc_state("DataChannel CLOSE", &peer_state, &dc).await;
                break;
            }
            DataChannelEvent::OnClosing => {
                println!("[HOST] DataChannel CLOSING: {}", label);
            }
            DataChannelEvent::OnError => {
                eprintln!("[HOST] DataChannel error: {}", label);
                log_pc_state("DataChannel ERROR", &peer_state, &dc).await;
            }
            DataChannelEvent::OnBufferedAmountLow | DataChannelEvent::OnBufferedAmountHigh => {}
            _ => {}
        }

        if let Ok(mut active) = active_data_channel_labels.lock() {
            active.remove(&label);
        }
    }
}

fn spawn_config_sender(
    dc: Arc<dyn DataChannel>,
    nvenc_err_rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<String>>>
) {
    tokio::spawn(async move {
        loop {
            if !data_channel_is_open(&dc).await {
                break;
            }

            let line = {
                let mut rx = nvenc_err_rx.lock().await;
                tokio::select! {
                    line = rx.recv() => line,
                    _ = sleep(Duration::from_millis(250)) => continue
                }
            };

            let Some(line) = line else {
                break;
            };

            if let Some(rest) = line.strip_prefix("[DC_SEND] CFG CHANGED ") {
                match rest.trim().parse::<CfgSend>() {
                    Ok(cfg) => {
                        let config_message = json!({
                            "type": CONFIG_TYPE,
                            "fps": cfg.fps,
                            "bps": cfg.bps,
                            "from": FROM_HOST
                        })
                        .to_string();

                        if let Err(e) = dc.send_text(&config_message).await {
                            eprintln!("[HOST] failed to send dc_cfg: {:?}", e);
                            break;
                        }
                    }
                    Err(e) => {
                        eprintln!("[HOST] invalid config: {:?} ({})", e, line);
                    }
                }
            }
        }
    });
}

fn spawn_rumble_sender(
    dc: Arc<dyn DataChannel>,
    current_controller: Arc<Mutex<VirtualPadType>>,
    xbox_rumble_tx: broadcast::Sender<XboxRumbleState>,
    ps_rumble_tx: broadcast::Sender<PsRumbleState>
) {
    tokio::spawn(async move {
        let mut xbox_rumble_rx = xbox_rumble_tx.subscribe();
        let mut ps_rumble_rx = ps_rumble_tx.subscribe();

        loop {
            if !data_channel_is_open(&dc).await {
                break;
            }

            let selected_controller = current_controller
                .lock()
                .map(|controller| *controller)
                .unwrap_or(VirtualPadType::Xbox360);

            let rumble_message = if selected_controller == VirtualPadType::Xbox360 {
                tokio::select! {
                    result = xbox_rumble_rx.recv() => match result {
                        Ok(rumble) => Some((rumble.large, rumble.small)),
                        Err(broadcast::error::RecvError::Lagged(count)) => {
                            eprintln!("[HOST] Xbox rumble broadcast lagged: {}", count);
                            None
                        }
                        Err(broadcast::error::RecvError::Closed) => break
                    },
                    _ = sleep(Duration::from_millis(100)) => None
                }
            } else {
                tokio::select! {
                    result = ps_rumble_rx.recv() => match result {
                        Ok(rumble) => Some((rumble.large, rumble.small)),
                        Err(broadcast::error::RecvError::Lagged(count)) => {
                            eprintln!("[HOST] DualShock rumble broadcast lagged: {}", count);
                            None
                        }
                        Err(broadcast::error::RecvError::Closed) => break
                    },
                    _ = sleep(Duration::from_millis(100)) => None
                }
            };

            let Some((large, small)) = rumble_message else {
                continue;
            };

            let small = if small > 0 { small.max(120) } else { 0 };

            let message = json!({
                "type": RUMBLE_TYPE,
                "large": large,
                "small": small,
                "duration_ms": RUMBLE_DURATION_MS
            })
            .to_string();

            if let Err(e) = dc.send_text(&message).await {
                eprintln!("[HOST] failed to send rumble: {:?}", e);
                break;
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
async fn handle_data_channel_message(
    label: &str,
    data: &[u8],
    dc: &Arc<dyn DataChannel>,
    current_controller: &Arc<Mutex<VirtualPadType>>,
    last_gamepad_seq: &Arc<AtomicU32>,
    last_force_keyframe_at: &Arc<AtomicU64>,
    last_auto_adjust_higher_at: &Arc<AtomicU64>,
    last_auto_adjust_lower_at: &Arc<AtomicU64>,
    xbox_controller: &Arc<Mutex<Controller>>,
    ps_controller: &Arc<Mutex<Controller>>,
    auto_adjust: &Arc<Mutex<bool>>,
    nvenc_cmd_tx: &std::sync::mpsc::SyncSender<NvencCommand>,
    allowed_input: &str
) {
    if data.len() > MAX_DATA_CHANNEL_MESSAGE_BYTES {
        return;
    }

    // -------------------------------
    // CONTROLLER
    // -------------------------------
    if label == CONTROLLER_DATACHANNEL_LABEL {
        if !is_input_allowed(allowed_input, CONTROLLER_ALLOWED) {
            return;
        }

        if data.len() != CONTROLLER_DATA_LEN1 && data.len() != CONTROLLER_DATA_LEN2 {
            return;
        }

        let buttons = u16::from_le_bytes([data[0], data[1]]);
        let lt = data[2];
        let rt = data[3];
        let lx = i16::from_le_bytes([data[4], data[5]]);
        let ly = i16::from_le_bytes([data[6], data[7]]);
        let rx = i16::from_le_bytes([data[8], data[9]]);
        let ry = i16::from_le_bytes([data[10], data[11]]);

        let sequence = if data.len() >= CONTROLLER_SEQ {
            Some(u32::from_le_bytes([data[12], data[13], data[14], data[15]]))
        } else {
            None
        };

        let selected_controller = if data.len() >= CONTROLLER_DATA_LEN2 && data[CONTROLLER_SEQ] == 1 {
            VirtualPadType::Xbox360
        } else {
            VirtualPadType::DualShock4
        };

        if let Ok(mut selected) = current_controller.lock() {
            *selected = selected_controller;
        }

        let report = GamepadState {
            buttons,
            lt,
            rt,
            lx,
            ly,
            rx,
            ry
        };

        match selected_controller {
            VirtualPadType::Xbox360 => {
                if let Ok(mut controller) = xbox_controller.lock() {
                    if controller.client.is_none() {
                        return;
                    }

                    if let Err(e) = controller.update(report) {
                        eprintln!("[HOST] Xbox controller update failed: {:?}", e);
                    }
                }
            }
            VirtualPadType::DualShock4 | VirtualPadType::DualSenseCompat => {
                if let Ok(mut controller) = ps_controller.lock() {
                    if controller.client.is_none() {
                        return;
                    }

                    if let Err(e) = controller.update(report) {
                        eprintln!("[HOST] DualShock4/DualSense controller update failed: {:?}", e);
                    }
                }
            }
        }

        if let Some(sequence) = sequence {
            let previous = last_gamepad_seq.swap(sequence, Ordering::Relaxed);
            if previous != 0 {
                let expected = previous.wrapping_add(1);
                if sequence != expected {
                    println!(
                        "[HOST GAMEPAD GAP] prev={} current={} lost_or_reordered={}",
                        previous,
                        sequence,
                        sequence.wrapping_sub(expected)
                    );
                }
            }
        }

        return;
    }
}

fn command_args<'a>(line: &'a str, command: &str) -> Option<&'a str> {
    let (name, args) = line.split_once(char::is_whitespace)?;

    if name.eq_ignore_ascii_case(command.trim()) {
        Some(args.trim())
    } else {
        None
    }
}

fn spawn_stdin_router(
    audio_cmd_tx: std::sync::mpsc::SyncSender<AudioCommand>,
    nvenc_cmd_tx: std::sync::mpsc::SyncSender<NvencCommand>,
    quit_tx: std::sync::mpsc::Sender<()>,
    auto_adjust: Arc<Mutex<bool>>
) {
    std::thread::spawn(move || {
        use std::io::{self, BufRead};

        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            
            // Remove UTF-8 BOM if it exists at the beginning
            let line = line.trim_start();
            let line = line.strip_prefix('\u{feff}').unwrap_or(line);
            let line = line.trim();

            if line.is_empty() {
                continue;
            }

            if let Some(rest) = command_args(line, CHANGE_STREAM_COMMAND) {
                match rest.trim().parse::<ModeChanger>() {
                    Ok(stream) => {
                        if let Ok(mut adjust_cfg) = auto_adjust.lock() {
                            *adjust_cfg = &stream.mode == AUTO_ADJUST_MODE;
                        }
                        let _ = nvenc_cmd_tx.try_send(NvencCommand::ChangeStream(stream.screen.clone(), stream.mode.clone()));
                        eprintln!("[HOST] requested change stream: screen={} mode={}", stream.screen, stream.mode);
                    }
                    Err(e) => {
                        eprintln!("[HOST] invalid change-stream command: {:?}", e);
                    }
                }
            }
            else if let Some(rest) = command_args(line, AUDIO_PID_COMMAND) {
                match rest.trim().parse::<u32>() {
                    Ok(pid) if pid > 0 => {
                        let _ = audio_cmd_tx.try_send(AudioCommand::UsePid(pid));
                        eprintln!("[HOST] requested audio switch to selected process");
                    }
                    Ok(_) => {
                        eprintln!("[HOST] invalid PID: zero is not allowed");
                    }
                    Err(e) => {
                        eprintln!("[HOST] invalid PID: {:?}", e);
                    }
                }
            } 
            else if line.eq_ignore_ascii_case(AUDIO_STOP_COMMAND) {
                let _ = audio_cmd_tx.try_send(AudioCommand::Stop);
                eprintln!("[HOST] requested audio stop");
            } else if line.eq_ignore_ascii_case(AUDIO_SYSTEM_COMMAND) {
                let _ = audio_cmd_tx.try_send(AudioCommand::UseSystemMix);
                eprintln!("[HOST] requested audio switch to system mix");
            } else if line.eq_ignore_ascii_case(QUIT_COMMAND) {
                let _ = quit_tx.send(());
                std::process::exit(0);
            } else {
                eprintln!("[HOST] {}", COMMAND_HELPER);
            }
        }
    });
}

fn spawn_audio_helper(pid: u32) -> Result<AudioHelper> {
    let helper_exe = companion_exe_path("ProcessAudioCapture.exe")?;
    let mut child = Command::new(&helper_exe)
        .arg(pid.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| anyhow!("failed to spawn ProcessAudioCapture.exe: {:?}", e))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("failed to take helper stdout"))?;

    Ok(AudioHelper { child, stdout })
}

fn spawn_system_mix_helper() -> Result<AudioHelper> {
    let helper_exe = companion_exe_path("SystemMixCapture.exe")?;
    let mut child = Command::new(&helper_exe)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| anyhow!("failed to spawn SystemMixCapture.exe: {:?}", e))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("failed to take helper stdout"))?;

    Ok(AudioHelper { child, stdout })
}

fn read_exact_pcm_20ms(stdout: &mut ChildStdout) -> std::io::Result<Vec<i16>> {
    // 48kHz, stereo, 16bit, 20ms
    // 48000 * 0.02 = 960 frames
    // 960 * 2ch * 2bytes = 3840 bytes
    let mut buf = [0u8; 3840];
    stdout.read_exact(&mut buf)?;

    let mut pcm = Vec::with_capacity(1920);
    for chunk in buf.chunks_exact(2) {
        pcm.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }

    Ok(pcm)
}

fn extract_fps_from_nvenc_log(line: &str) -> Option<u64> {
    let at = line.find('@')?;
    let after_at = &line[at + 1..];
    let digit_len = after_at
        .as_bytes()
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();

    if digit_len == 0 {
        return None;
    }

    let (digits, suffix) = after_at.split_at(digit_len);
    if !suffix.starts_with("fps") {
        return None;
    }

    let fps = digits.parse::<u64>().ok()?;
    if !(1..=240).contains(&fps) {
        return None;
    }

    Some(fps)
}

fn read_packet<R: Read>(r: &mut R) -> std::io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;

    if len > MAX_ENCODED_VIDEO_PACKET_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("encoded packet length {} is outside the allowed range", len),
        ));
    }

    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

fn split_annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;

    while i + 3 < data.len() {
        let sc_len = if i + 4 <= data.len() && &data[i..i + 4] == [0, 0, 0, 1] {
            4
        } else if &data[i..i + 3] == [0, 0, 1] {
            3
        } else {
            i += 1;
            continue;
        };

        let start = i + sc_len;
        i = start;

        let mut end = data.len();
        let mut j = i;
        while j + 3 < data.len() {
            if (j + 4 <= data.len() && &data[j..j + 4] == [0, 0, 0, 1])
                || &data[j..j + 3] == [0, 0, 1]
            {
                end = j;
                break;
            }
            j += 1;
        }

        if start < end {
            out.push(&data[start..end]);
        }
        i = end;
    }

    out
}

fn rebuild_annexb_without_aud(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let nals = split_annexb_nals(data);

    for nal in nals {
        if nal.is_empty() {
            continue;
        }

        let nal_type = nal[0] & 0x1f;

        if nal_type == 9 {
            continue;
        }

        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
    }

    out
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

async fn log_pc_state(
    prefix: &str,
    peer_state: &Arc<Mutex<WebRtcPeerState>>,
    dc: &Arc<dyn DataChannel>
) {
    let snapshot = peer_state.lock().map(|state| state.clone()).unwrap_or_default();
    let label = dc.label().await.unwrap_or_else(|_| "<closed>".to_owned());
    let ready_state = dc.ready_state().await;
    let outstanding_bytes = dc.outstanding_bytes().await;

    println!(
        "\n[HOST] {}\ntime: {}\nDataChannel: {}\npcConnectionState: {}\niceConnectionState: {}\niceGatheringState: {}\n signalingState: {}\ndcReadyState: {:?}\ndcOutstandingBytes: {:?}",
        prefix,
        now_millis(),
        label,
        snapshot.connection,
        snapshot.ice_connection,
        snapshot.ice_gathering,
        snapshot.signaling,
        ready_state,
        outstanding_bytes
    );
}

fn validate_session_id(session_id: &str) -> Result<()> {
    if session_id.is_empty()
        || session_id.len() > SESSION_ID_LEN
        || session_id.chars().any(char::is_control)
        || session_id.trim() != session_id
    {
        return Err(anyhow!("invalid session ID format or length"));
    }
    Ok(())
}

fn companion_exe_path(file_name: &str) -> Result<PathBuf> {
    let current_exe = std::env::current_exe()
        .map_err(|e| anyhow!("failed to resolve current executable path: {:?}", e))?;
    let directory = current_exe
        .parent()
        .ok_or_else(|| anyhow!("current executable has no parent directory"))?;
    let path = directory.join(file_name);

    if !path.is_file() {
        return Err(anyhow!("required helper executable not found: {:?}", path));
    }

    Ok(path)
}

fn is_supported_data_channel_label(label: &str) -> bool {
    label == INPUT_DATACHANNEL_LABEL
        || label == CONTROLLER_DATACHANNEL_LABEL
}

fn is_input_allowed(allowed: &str, required: &str) -> bool {
    // Accept a JSON string array or a common delimited string, but always compare
    // complete permission tokens rather than substrings.
    if let Ok(values) = serde_json::from_str::<Vec<String>>(allowed) {
        return values.iter().any(|value| value == required);
    }

    allowed
        .split(|character: char| {
            character.is_ascii_whitespace()
                || matches!(character, ',' | ';' | '|' | '+')
        })
        .any(|token| token == required)
}

fn allow_rate_limited_action(last_action_at: &AtomicU64, minimum_interval_ms: u64) -> bool {
    let now = now_millis();

    loop {
        let previous = last_action_at.load(Ordering::Relaxed);
        if now.saturating_sub(previous) < minimum_interval_ms {
            return false;
        }

        if last_action_at
            .compare_exchange_weak(previous, now, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            return true;
        }
    }
}