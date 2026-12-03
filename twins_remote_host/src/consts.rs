use std::time::Duration;

// -------------------------------
// WebRTC SSRC
// -------------------------------
// Fixed SSRC. Use a different value for each track.
// The same value must also be used when writing samples.
pub const VIDEO_SSRC: u32 = 0x5457_0001;
pub const AUDIO_SSRC: u32 = 0x5457_0002;

// -------------------------------
// Environment Variable Name
// -------------------------------
pub const SIGNAL_BASE_URL_STR: &str = "SIGNAL_BASE_URL";
pub const HOST_JOIN_SECRET_STR: &str = "TWINSREMOTE_HOST_JOIN_SECRET";

// -------------------------------
// Session Config
// -------------------------------
pub const SESSION_ID_LEN: usize = 36;
pub const HOST_JOIN_SECRET_LEN: usize = 64;

// -------------------------------
// Host Authentication
// -------------------------------
pub const HOST_TOKEN_LEN_MIN: usize = 32;
pub const HOST_TOKEN_LEN_MAX: usize = 256;

// -------------------------------
// Http Request/Response
// -------------------------------
pub const CONTENT_TYPE_LABEL: &str = "content-type";
pub const CONTENT_TYPE_APPLICATION_JSON: &str = "application/json";

// -------------------------------
// Stream Video
// -------------------------------
pub const VIDEO_QUEUE_CAPACITY: usize = 16;
pub const VIDEO_MIME_TYPE: &str = "video/H264";
pub const VIDEO_CLOCK_RATE: u32 = 90_000;
pub const VIDEO_CHANNELS: u16 = 0;
pub const VIDEO_SDP_FMTP_LINE: &str = "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f";
pub const VIDEO_STREAM_ID: &str = "video";
pub const VIDEO_TRACK_ID: &str = "nvenc";
pub const VIDEO_LABEL: &str = VIDEO_TRACK_ID;

// 30fps
pub const VIDEO_FRAME_DURATION: Duration = Duration::from_micros(33_333);

// -------------------------------
// Command from DataChannel
// -------------------------------
pub const FORCE_KEYFRAME_TYPE: &str = "force_keyframe";

// -------------------------------
// Stream Audio
// -------------------------------
pub const AUDIO_MIME_TYPE: &str = "audio/opus";
pub const AUDIO_CLOCK_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u16 = 2;
pub const AUDIO_SDP_FMTP_LINE: &str = "minptime=10;useinbandfec=1";
pub const AUDIO_STREAM_ID: &str = "audio";
pub const AUDIO_TRACK_ID: &str = "webrtc-rs";
pub const AUDIO_LABEL: &str = AUDIO_TRACK_ID;
pub const AUDIO_BUFFER: usize = 3;

// -------------------------------
// Capping
// -------------------------------
pub const CAP_THRESHOLD: u32 = 10;

// -------------------------------
// DataChannel
// -------------------------------
pub const INPUT_DATACHANNEL_LABEL: &str = "input";
pub const CONTROLLER_DATACHANNEL_LABEL: &str = "controller";

pub const DC_PING_TYPE: &str = "dc_ping";
pub const DC_PONG_TYPE: &str = "dc_pong";

// Apply the number of DataChannels
pub const MAX_SUPPORTED_DATA_CHANNELS: usize = 2;
pub const MAX_DATA_CHANNEL_MESSAGE_BYTES: usize = 64 * 1024;
pub const MAX_ENCODED_VIDEO_PACKET_BYTES: usize = 16 * 1024 * 1024;
pub const NVENC_CONFIG_QUEUE_CAPACITY: usize = 8;
pub const NVENC_COMMAND_QUEUE_CAPACITY: usize = 32;
pub const AUDIO_COMMAND_QUEUE_CAPACITY: usize = 8;
pub const MICROPHONE_QUEUE_CAPACITY: usize = 5;
pub const AUTO_ADJUST_HIGHER_MIN_INTERVAL_MS: u64 = 300000;
pub const AUTO_ADJUST_LOWER_MIN_INTERVAL_MS: u64 = 15000;
pub const FORCE_KEYFRAME_MIN_INTERVAL_MS: u64 = 1_000;

// -------------------------------
// Config
// -------------------------------
pub const CONFIG_TYPE: &str = "config";
pub const FROM_HOST: &str = "host";

// -------------------------------
// Client Input Type
// -------------------------------
pub const CONTROLLER_ALLOWED: &str = "controller";

// -------------------------------
// Controller Utilities
// -------------------------------
pub const CONTROLLER_DATA_LEN1: usize = 13;
pub const CONTROLLER_DATA_LEN2: usize = 17;
pub const CONTROLLER_SEQ: usize = 16;

// -------------------------------
// Controller Buttons
// -------------------------------
pub const BUTTON_UP: u16        = 0x0001;
pub const BUTTON_DOWN: u16      = 0x0002;
pub const BUTTON_LEFT: u16      = 0x0004;
pub const BUTTON_RIGHT: u16     = 0x0008;

pub const BUTTON_START: u16     = 0x0010;
pub const BUTTON_BACK: u16      = 0x0020;
pub const BUTTON_LS: u16        = 0x0040;
pub const BUTTON_RS: u16        = 0x0080;

pub const BUTTON_LB: u16        = 0x0100;
pub const BUTTON_RB: u16        = 0x0200;
pub const BUTTON_GUIDE: u16     = 0x0400;
pub const BUTTON_TOUCHPAD: u16  = 0x0800;

pub const BUTTON_A: u16         = 0x1000;
pub const BUTTON_B: u16         = 0x2000;
pub const BUTTON_X: u16         = 0x4000;
pub const BUTTON_Y: u16         = 0x8000;

// -------------------------------
// Controller Rumble
// -------------------------------
pub const RUMBLE_TYPE: &str = "rumble";
pub const RUMBLE_DURATION_MS: u8 = 120;

// -------------------------------
// Auto Adjust
// -------------------------------
pub const AUTO_ADJUST_MODE: &str = "autoAdjust1080p";
pub const AUTO_ADJUST_HIGHER_QUALITY: &str = "auto_adjust_higher_quality";
pub const AUTO_ADJUST_LOWER_QUALITY: &str = "auto_adjust_lower_quality";

// -------------------------------
// Command from Host
// -------------------------------
pub const CHANGE_STREAM_COMMAND: &str = "change_stream ";
pub const SET_PRESET_COMMAND: &str    = "set_preset ";
pub const AUDIO_PID_COMMAND: &str     = "pid ";
pub const AUDIO_STOP_COMMAND: &str    = "audio_stop";
pub const AUDIO_SYSTEM_COMMAND: &str  = "system";
pub const QUIT_COMMAND: &str = "quit";

pub const COMMAND_HELPER: &str = "[HOST] commands: pid <number> / audio_stop / system / quit / change_stream <screen> <mode>";