use anyhow::{anyhow, Result};
use std::collections::HashSet;
use std::{env, u8};
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Arc, Mutex
};
use std::time::Instant;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::time::{sleep, Duration};

use rtc::media::Sample;
use rtc::media_stream::MediaStreamTrack;
use rtc::rtp_transceiver::rtp_sender::{
    RTCRtpCodec, RTCRtpCodingParameters, RTCRtpEncodingParameters, RtpCodecKind
};

use webrtc::data_channel::DataChannel;
use webrtc::rtp_transceiver::RtpSender;
use webrtc::peer_connection::{
    register_default_interceptors, MediaEngine, PeerConnection, PeerConnectionBuilder,
    PeerConnectionEventHandler, Registry, RTCConfigurationBuilder, RTCIceConnectionState,
    RTCIceServer, RTCIceTransportPolicy, RTCPeerConnectionIceEvent, RTCSessionDescription,
    RTCIceCandidateInit, RTCIceGatheringState, RTCPeerConnectionState, RTCSignalingState
};
use webrtc::media_stream::track_local::TrackLocal;
use webrtc::media_stream::track_local::static_sample::TrackLocalStaticSample;

use crate::env::{IceConfig, validate_signal_base_url};
use crate::consts::{
    SIGNAL_BASE_URL_STR,
    SESSION_ID_LEN, HOST_JOIN_SECRET_LEN,
    HOST_TOKEN_LEN_MIN, HOST_TOKEN_LEN_MAX,
    CONTENT_TYPE_LABEL, CONTENT_TYPE_APPLICATION_JSON,
    VIDEO_SSRC, AUDIO_SSRC,
    VIDEO_MIME_TYPE, VIDEO_CLOCK_RATE, VIDEO_CHANNELS, VIDEO_SDP_FMTP_LINE, VIDEO_STREAM_ID, VIDEO_TRACK_ID, VIDEO_LABEL,
    AUDIO_MIME_TYPE, AUDIO_CLOCK_RATE, AUDIO_CHANNELS, AUDIO_SDP_FMTP_LINE, AUDIO_STREAM_ID, AUDIO_TRACK_ID, AUDIO_LABEL,
    COMMAND_HELPER
};

#[derive(Debug, Clone, Default)]
pub struct WebRtcPeerState {
    pub connection: String,
    pub ice_connection: String,
    pub ice_gathering: String,
    pub signaling: String
}

#[derive(Clone)]
pub struct WebRtcSender {
    pub video_track: Arc<TrackLocalStaticSample>,
    pub audio_track: Arc<TrackLocalStaticSample>,
    pub peer: Arc<dyn PeerConnection>,
    pub peer_state: Arc<Mutex<WebRtcPeerState>>,
    video_sender: Arc<dyn RtpSender>,
    audio_sender: Arc<dyn RtpSender>,
    video_payload_type: Arc<AtomicU8>,
    audio_payload_type: Arc<AtomicU8>,
    signal_base_url: String,
    session_id: String,
    auth_token: String,
    http: Client
}

#[derive(Debug, Deserialize)]
struct CandidatePollResponse {
    candidates: Vec<RTCIceCandidateInit>
}

#[derive(Debug, Serialize)]
struct JoinSessionRequest<'a> {
    #[serde(rename = "sessionId")]
    session_id: &'a str,
    #[serde(rename = "hostJoinSecret")]
    host_join_secret: &'a str
}

#[derive(Debug, Deserialize)]
struct JoinSessionResponse {
    #[serde(rename = "hostToken")]
    host_token: String
}

#[derive(Debug, Clone, Serialize)]
pub struct AllowedInput {
    pub input: String
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct StreamPolicy {
    pub mode: String,
    pub cap: Option<StreamCap>
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct StreamCap {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    #[serde(rename = "averageBitrate")]
    pub average_bitrate: u32,
    #[serde(rename = "maxBitrate")]
    pub max_bitrate: u32,
    #[serde(rename = "vbvBufferSize")]
    pub vbv_buffer_size: u32,
    #[serde(rename = "vbvInitialDelay")]
    pub vbv_initial_delay: u32,
    #[serde(rename = "gopLength")]
    pub gop_length: u32,
    #[serde(rename = "idrPeriod")]
    pub idr_period: u32,
    #[serde(rename = "repeatSpsPps")]
    pub repeat_sps_pps: bool,
    #[serde(rename = "outputAud")]
    pub output_aud: bool,
    #[serde(rename = "maxRefFrames")]
    pub max_ref_frames: u32,
    #[serde(rename = "profileGuid")]
    pub profile_guid: String,
    #[serde(rename = "presetGuid")]
    pub preset_guid: String,
    #[serde(rename = "tuningInfo")]
    pub tuning_info: String,
    #[serde(rename = "enableLookahead")]
    pub enable_lookahead: bool,
    #[serde(rename = "lookaheadDepth")]
    pub lookahead_depth: u32,
    #[serde(rename = "disableIadapt")]
    pub disable_iadapt: bool,
    #[serde(rename = "disableBadapt")]
    pub disable_badapt: bool
}

fn with_session_id(base: &str, path: &str, session_id: &str) -> String {
    format!(
        "{}/{}?sessionId={}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/'),
        urlencoding::encode(session_id)
    )
}

fn candidate_dedup_key(c: &RTCIceCandidateInit) -> String {
    format!(
        "{}|{:?}|{:?}|{:?}",
        c.candidate,
        c.sdp_mid,
        c.sdp_mline_index,
        c.username_fragment
    )
}

#[derive(Clone)]
struct HostPeerHandler {
    signal_post_url: String,
    auth_token: String,
    http: Client,
    data_channel_tx: mpsc::Sender<Arc<dyn DataChannel>>,
    ice_connected: Arc<AtomicBool>,
    peer_state: Arc<Mutex<WebRtcPeerState>>
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for HostPeerHandler {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        match event.candidate.to_json() {
            Ok(candidate_json) => {
                println!(
                    "HOST ICE CANDIDATE: {}",
                    serde_json::to_string(&candidate_json).unwrap_or_default()
                );

                if let Err(e) = self
                    .http
                    .post(&self.signal_post_url)
                    .bearer_auth(&self.auth_token)
                    .header(CONTENT_TYPE_LABEL, CONTENT_TYPE_APPLICATION_JSON)
                    .json(&candidate_json)
                    .send()
                    .await
                {
                    eprintln!("[ERR] failed to post host candidate: {:?}", e);
                }
            }
            Err(e) => {
                eprintln!("[ERR] failed to convert host candidate to json: {:?}", e);
            }
        }
    }

    async fn on_ice_connection_state_change(&self, state:  RTCIceConnectionState) {
        println!("[HOST] ICE state changed: {:?}", state);
        if let Ok(mut snapshot) = self.peer_state.lock() {
            snapshot.ice_connection = format!("{:?}", state);
        }

        match state {
            RTCIceConnectionState::Connected | RTCIceConnectionState::Completed => {
                self.ice_connected.store(true, Ordering::Release);
                println!("[STATE] ICE_CONNECTED");
                eprintln!("[HOST] audio command input enabled");
                eprintln!("{}", COMMAND_HELPER);
            }
            RTCIceConnectionState::Disconnected
            | RTCIceConnectionState::Failed
            | RTCIceConnectionState::Closed => {
                println!("[STATE] ICE_DISCONNECTED");
            }
            _ => {}
        }
    }

    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        println!("ICE gathering state: {:?}", state);
        if let Ok(mut snapshot) = self.peer_state.lock() {
            snapshot.ice_gathering = format!("{:?}", state);
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if let Ok(mut snapshot) = self.peer_state.lock() {
            snapshot.connection = format!("{:?}", state);
        }
        println!("[HOST] peer connection state changed: {:?}", state);
    }

    async fn on_signaling_state_change(&self, state: RTCSignalingState) {
        if let Ok(mut snapshot) = self.peer_state.lock() {
            snapshot.signaling = format!("{:?}", state);
        }
        println!("[HOST] signaling state changed: {:?}", state);
    }

    async fn on_data_channel(&self, data_channel: Arc<dyn DataChannel>) {
        match data_channel.label().await {
            Ok(label) => println!("[HOST] received DataChannel (label length={})", label.len()),
            Err(e) => eprintln!("[HOST] received DataChannel but could not read label: {:?}", e)
        }

        if self.data_channel_tx.try_send(data_channel.clone()).is_err() {
            eprintln!("[HOST] DataChannel dispatcher queue unavailable; closing new channel");
            if let Err(e) = data_channel.close().await {
                eprintln!("[HOST] failed to close rejected DataChannel: {:?}", e);
            }
        }
    }
}

async fn resolve_payload_type(
    sender: &Arc<dyn RtpSender>,
    cache: &AtomicU8,
    mime_type: &str
) -> Result<u8> {
    let cached = cache.load(Ordering::Acquire);
    if cached != u8::MAX {
        return Ok(cached);
    }

    // Resolve by media type from the negotiated sender parameters
    // Do not assume a browser-specific dynamic payload type
    let parameters = sender
        .get_parameters()
        .await
        .map_err(|e| anyhow!("failed to get {} RTP parameters: {:?}", mime_type, e))?;

    let payload_type = parameters
        .rtp_parameters
        .codecs
        .iter()
        .find(|codec| codec.rtp_codec.mime_type.eq_ignore_ascii_case(mime_type))
        .map(|codec| codec.payload_type)
        .ok_or_else(|| anyhow!("no negotiated payload type for {} track yet", mime_type))?;

    cache.store(payload_type, Ordering::Release);
    Ok(payload_type)
}

impl WebRtcSender {
    pub async fn new(
        ice: IceConfig,
        session_id: &str,
        auth_token: &str,
        data_channel_tx: mpsc::Sender<Arc<dyn DataChannel>>,
        ice_connected: Arc<AtomicBool>,
        peer_state: Arc<Mutex<WebRtcPeerState>>
    ) -> Result<Self> {
        let mut m = MediaEngine::default();
        m.register_default_codecs()?;

        let registry = register_default_interceptors(Registry::new(), &mut m)?;

        let turn_username = ice
            .ice_servers
            .get(1)
            .and_then(|server| server.username.clone())
            .ok_or_else(|| anyhow!("TURN username not found in IceConfig.ice_servers[1]"))?;
        let turn_credential = ice
            .ice_servers
            .get(1)
            .and_then(|server| server.credential.clone())
            .ok_or_else(|| anyhow!("TURN credential not found in IceConfig.ice_servers[1]"))?;

        let stun_server = ice
            .ice_servers
            .first()
            .ok_or_else(|| anyhow!("STUN server not found in IceConfig.ice_servers[0]"))?;
        let turn_server = &ice.ice_servers[1];

        let configuration = RTCConfigurationBuilder::default()
            .with_ice_servers(vec![
                RTCIceServer {
                    urls: stun_server.urls.clone(),
                    ..Default::default()
                },
                RTCIceServer {
                    urls: turn_server.urls.clone(),
                    username: turn_username,
                    credential: turn_credential,
                    ..Default::default()
                }
            ])
            .with_ice_transport_policy(RTCIceTransportPolicy::All)
            .build();

        let http = Client::new();
        let signal_base_url = env::var(SIGNAL_BASE_URL_STR).map_err(|e| anyhow!("{} is not set: {:?}", SIGNAL_BASE_URL_STR, e))?;

        let handler = Arc::new(HostPeerHandler {
            signal_post_url: with_session_id(
                &signal_base_url,
                "/host-candidate",
                session_id
            ),
            auth_token: auth_token.to_owned(),
            http: http.clone(),
            data_channel_tx,
            ice_connected,
            peer_state: peer_state.clone()
        });

        let raw_peer = PeerConnectionBuilder::new()
            .with_configuration(configuration)
            .with_media_engine(m)
            .with_interceptor_registry(registry)
            .with_handler(handler)
            .with_udp_addrs(vec!["0.0.0.0:0"])
            .build()
            .await?;
        let peer: Arc<dyn PeerConnection> = Arc::new(raw_peer);

        // H.264 track. This keeps the original format pearameters used by NvEnc.exe.
        let video_codec = RTCRtpCodec {
            mime_type: VIDEO_MIME_TYPE.to_owned(),
            clock_rate: VIDEO_CLOCK_RATE,
            channels: VIDEO_CHANNELS,
            sdp_fmtp_line: VIDEO_SDP_FMTP_LINE.to_owned(),
            rtcp_feedback: vec![]
        };

        let video_media_track = MediaStreamTrack::new(
            VIDEO_STREAM_ID.to_owned(),
            VIDEO_TRACK_ID.to_owned(),
            VIDEO_LABEL.to_owned(),
            RtpCodecKind::Video,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    ssrc: Some(VIDEO_SSRC),
                    ..Default::default()
                },
                codec: video_codec,
                ..Default::default()
            }]
        );

        let video_track = Arc::new(TrackLocalStaticSample::new(
            Instant::now(),
            video_media_track
        )?);
        let video_track_for_peer: Arc<dyn TrackLocal> = video_track.clone();
        let video_sender = peer.add_track(video_track_for_peer).await?;

        // Opus audio track (48 kHz, stereo), matching AudioEncoder's output
        let audio_codec = RTCRtpCodec {
            mime_type: AUDIO_MIME_TYPE.to_owned(),
            clock_rate: AUDIO_CLOCK_RATE,
            channels: AUDIO_CHANNELS,
            sdp_fmtp_line: AUDIO_SDP_FMTP_LINE.to_owned(),
            rtcp_feedback: vec![]
        };

        let audio_media_track = MediaStreamTrack::new(
            AUDIO_STREAM_ID.to_owned(),
            AUDIO_TRACK_ID.to_owned(),
            AUDIO_LABEL.to_owned(),
            RtpCodecKind::Audio,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    ssrc: Some(AUDIO_SSRC),
                    ..Default::default()
                },
                codec: audio_codec,
                ..Default::default()
            }]
        );

        let audio_track = Arc::new(TrackLocalStaticSample::new(
            Instant::now(),
            audio_media_track
        )?);
        let audio_track_for_peer: Arc<dyn TrackLocal> = audio_track.clone();
        let audio_sender = peer.add_track(audio_track_for_peer).await?;

        Ok(Self {
            video_track,
            audio_track,
            peer,
            peer_state,
            video_sender,
            audio_sender,
            video_payload_type: Arc::new(AtomicU8::new(u8::MAX)),
            audio_payload_type: Arc::new(AtomicU8::new(u8::MAX)),
            signal_base_url,
            session_id: session_id.to_owned(),
            auth_token: auth_token.to_owned(),
            http,
        })
    }

    pub async fn join_session(session_id: &str, host_join_secret: &str) -> Result<String> {
        if session_id.is_empty() || session_id.len() > SESSION_ID_LEN || session_id.trim() != session_id {
            return Err(anyhow!("invalid session ID"));
        }
        if host_join_secret.len() != HOST_JOIN_SECRET_LEN || !host_join_secret.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(anyhow!("invalid host join secret format"));
        }

        let base_url = env::var(SIGNAL_BASE_URL_STR)
            .map_err(|e| anyhow!("{} is not set: {:?}", SIGNAL_BASE_URL_STR, e))?;
        validate_signal_base_url(&base_url)?;
        let url = format!("{}/join-session", base_url.trim_end_matches('/'));
        let http = Client::new();
        let response = http
            .post(&url)
            .json(&JoinSessionRequest {
                session_id,
                host_join_secret
            })
            .send()
            .await?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!("join-session failed: status={} body={}", status, body));
        }

        let payload: JoinSessionResponse = response.json().await?;
        if payload.host_token.len() < HOST_TOKEN_LEN_MIN || payload.host_token.len() > HOST_TOKEN_LEN_MAX {
            return Err(anyhow!("join-session returned an invalid host token"));
        }

        Ok(payload.host_token)
    }

    pub async fn write_video_sample(&self, sample: &Sample) -> Result<()> {
        let payload_type = resolve_payload_type(
            &self.video_sender,
            &self.video_payload_type,
            VIDEO_MIME_TYPE
        )
        .await?;

        self.video_track
            .write_sample(VIDEO_SSRC, payload_type, sample, &[])
            .await?;

        Ok(())
    }

    pub async fn write_audio_sample(&self, sample: &Sample) -> Result<()> {
        let payload_type = resolve_payload_type(
            &self.audio_sender,
            &self.audio_payload_type,
            AUDIO_MIME_TYPE
        )
        .await?;

        self.audio_track
            .write_sample(AUDIO_SSRC, payload_type, sample, &[])
            .await?;

        Ok(())
    }

    pub async fn fetch_offer(&self) -> Result<Option<String>> {
        let url = with_session_id(
            &self.signal_base_url,
            "/offer",
            &self.session_id
        );
        let response = self
            .http
            .get(&url)
            .bearer_auth(&self.auth_token)
            .send()
            .await?;

        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }

        if !response.status().is_success() {
            return Err(anyhow!(
                "fetch_offer failed: {}",
                response.status()
            ));
        }

        Ok(Some(response.text().await?))
    }

    pub async fn set_remote_offer(&self, offer_json: &str) -> Result<()> {
        let offer: RTCSessionDescription = serde_json::from_str(offer_json)?;
        self.peer.set_remote_description(offer).await?;
        Ok(())
    }

    pub async fn create_and_set_local_answer(&self) -> Result<String> {
        let answer = self.peer.create_answer(None).await?;
        self.peer.set_local_description(answer).await?;

        // Local description is read back after applying it, rather than serializing
        // the pre-apply answer object
        let local_description = self
            .peer
            .local_description()
            .await
            .ok_or_else(|| anyhow!("local description was not set after creating answer"))?;

        Ok(serde_json::to_string(&local_description)?)
    }

    pub async fn post_answer(&self, answer_json: &str) -> Result<()> {
        let url = with_session_id(
            &self.signal_base_url,
            "/answer",
            &self.session_id
        );
        let value: serde_json::Value = serde_json::from_str(answer_json)?;

        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.auth_token)
            .header(CONTENT_TYPE_LABEL, CONTENT_TYPE_APPLICATION_JSON)
            .json(&value)
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(anyhow::anyhow!("post_answer failed: {}", resp.status()));
        }

        Ok(())
    }

    pub async fn start_client_candidate_polling(&self) {
        let url = with_session_id(
            &self.signal_base_url,
            "/client-candidate",
            &self.session_id,
        );
        let peer = self.peer.clone();
        let http = self.http.clone();
        let auth_token = self.auth_token.clone();
        let seen = Arc::new(Mutex::new(HashSet::<String>::new()));

        tokio::spawn(async move {
            loop {
                match http.get(&url).bearer_auth(&auth_token).send().await {
                    Ok(response) if response.status() == StatusCode::NO_CONTENT => {
                        sleep(Duration::from_millis(300)).await;
                        continue;
                    }
                    Ok(response) if response.status().is_success() => {
                        match response.json::<CandidatePollResponse>().await {
                            Ok(payload) => {
                                for candidate in payload.candidates {
                                    if candidate.candidate.trim().is_empty() {
                                        continue;
                                    }

                                    let key = candidate_dedup_key(&candidate);
                                    let is_new = {
                                        let mut seen_guard = match seen.lock() {
                                            Ok(guard) => guard,
                                            Err(poisoned) => poisoned.into_inner(),
                                        };
                                        seen_guard.insert(key)
                                    };
                                    if !is_new {
                                        continue;
                                    }

                                    match peer.add_ice_candidate(candidate.clone()).await {
                                        Ok(()) => println!(
                                            "CLIENT ICE added: {}",
                                            serde_json::to_string(&candidate).unwrap_or_default()
                                        ),
                                        Err(e) => {
                                            eprintln!("addIceCandidate error: {:?}", e)
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                eprintln!("failed to parse client candidates: {:?}", e)
                            }
                        }
                    }
                    Ok(response) => {
                        eprintln!("client candidate poll failed: {}", response.status());
                    }
                    Err(e) => {
                        eprintln!("poll client candidates error: {:?}", e);
                    }
                }

                sleep(Duration::from_millis(300)).await;
            }
        });
    }

    pub async fn post_allowed_input(&self, allowed: &AllowedInput) -> Result<()> {
        let url = with_session_id(
            &self.signal_base_url,
            "/allowed-input",
            &self.session_id
        );

        // The URL contains the session identifier; never write it to logs
        let response = self
            .http
            .post(&url)
            .bearer_auth(&self.auth_token)
            .header(CONTENT_TYPE_LABEL, CONTENT_TYPE_APPLICATION_JSON)
            .json(allowed)
            .send()
            .await?;

        if !response.status().is_success() {
            println!("[HOST] post_allowed_input failed: {}", response.status());
            return Err(anyhow!("post_allowed_input failed: {}", response.status()));
        }

        println!("[HOST] post_allowed_input success: {}", response.status());
        Ok(())
    }

    pub async fn fetch_stream_policy(&self) -> Result<Option<StreamPolicy>> {
        let url = with_session_id(
            &self.signal_base_url,
            "/stream-policy",
            &self.session_id
        );

        let response = self
            .http
            .get(&url)
            .bearer_auth(&self.auth_token)
            .send()
            .await?;

        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }

        if !response.status().is_success() {
            return Err(anyhow!(
                "[ERR] fetch_stream_policy failed: {}",
                response.status()
            ));
        }

        let policy = response.json::<StreamPolicy>().await?;

        Ok(Some(policy))
    }
}

impl AllowedInput {
    pub fn new(input: &str) -> Self {
        Self {
            input: input.to_owned()
        }
    }
}