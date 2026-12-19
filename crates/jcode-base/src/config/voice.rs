// Purpose: Define companion startup switches, Jarvis listening and synthesis limits and dictation defaults.
// Invariants: Listening bounds alone never enable microphone capture. Preserve optional endpoints and global device lists.
// Outbound module/file tree:
// crates/jcode-base/src/config/voice.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/config/voice.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/display_summary.rs
// ├── crates/jcode-base/src/config/jarvis_config_tests.rs
// └── crates/jcode-base/src/config/schema.rs
use serde::{Deserialize, Serialize};

/// `jcode companion` features. Each toggle is read when the companion starts,
/// except `autostart`, which clients read when they launch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CompanionConfig {
    /// Start the companion in the background when a Jcode client launches
    /// and none is running.
    pub autostart: bool,
    /// Copilot-key push-to-talk (Linux). Also needs `[dictation] global_devices`.
    pub voice: bool,
    /// Show a live waveform and transcript in the focused Jcode CLI while
    /// companion push-to-talk records.
    pub voice_waveform: bool,
    /// Show desktop notifications for companion voice state.
    pub voice_notifications: bool,
    /// Hold the laptop Fn key (Linux, `KEY_FN` on a `global_devices` keyboard)
    /// to talk to the running always-on Jarvis session from any window.
    /// Fn shortcuts (Fn+F-keys, Fn+arrows) never record. Off by default.
    pub jarvis_fn_key: bool,
    /// Key used by `jarvis_fn_key`: `"fn"` (default) or `"rightshift"`.
    /// Right Shift helps on laptops whose Fn never reaches Linux. Tap and
    /// hold work the same; Right Shift with another key types normally.
    pub jarvis_key: String,
    /// With `jarvis_fn_key`, an Fn hold while no always-on Jarvis runs opens
    /// one in a new terminal, records meanwhile, and sends the words once it
    /// is ready.
    pub jarvis_fn_launch: bool,
    /// Extra flags for a Jarvis opened by `jarvis_fn_launch`, after
    /// `--jarvis-always-on`, e.g. `["--jarvis-screen"]`.
    pub jarvis_fn_launch_args: Vec<String>,
    /// Open URLs and files for the server.
    pub open: bool,
    /// Open new terminal windows for the server.
    pub spawn_terminal: bool,
    /// Lid-close override while agents work (macOS/Windows).
    pub lid: bool,
    /// Hourly browser bridge auto-update.
    pub browser_updates: bool,
}

impl Default for CompanionConfig {
    fn default() -> Self {
        Self {
            autostart: true,
            voice: true,
            voice_waveform: true,
            voice_notifications: true,
            jarvis_fn_key: false,
            jarvis_key: "fn".to_string(),
            jarvis_fn_launch: true,
            jarvis_fn_launch_args: Vec::new(),
            open: true,
            spawn_terminal: true,
            lid: true,
            browser_updates: true,
        }
    }
}

/// Jarvis speech-output configuration. Synthesis services and voice models
/// remain external to Jcode.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct JarvisConfig {
    /// Expand Jarvis requests into readable transcript, status, context and instruction sections.
    pub show_raw_requests: bool,
    /// Show the original user payload instead of the clean or expanded presentation.
    pub show_exact_request_payload: bool,
    pub speech: JarvisSpeechConfig,
    pub listening: JarvisListeningConfig,
}

/// Bounds for the explicitly enabled always-listening client. These settings
/// do not enable microphone access on their own.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct JarvisListeningConfig {
    pub max_agent_turns_per_hour: u32,
    pub action_probability: f64,
    /// Sound played when speech triggers Jarvis. Empty string disables it.
    pub trigger_sound: String,
    /// Keep one idle Nari connection ready so speech onset skips the handshake.
    /// It carries no audio while idle.
    pub warm_nari: bool,
}

impl Default for JarvisListeningConfig {
    fn default() -> Self {
        Self {
            max_agent_turns_per_hour: 0,
            action_probability: 0.5,
            trigger_sound: "/usr/share/sounds/freedesktop/stereo/message-new-instant.oga".into(),
            warm_nari: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct JarvisSpeechConfig {
    /// Full OpenAI-compatible POST endpoint returning WAV audio.
    /// None selects the free local eSpeak placeholder.
    pub endpoint: Option<String>,
    pub model: String,
    pub voice: String,
    /// Name of an environment variable, never the secret itself.
    pub api_key_env: Option<String>,
}

impl Default for JarvisSpeechConfig {
    fn default() -> Self {
        Self {
            endpoint: None,
            model: "piper-jarvis".into(),
            voice: "jarvis".into(),
            api_key_env: None,
        }
    }
}

/// External dictation / speech-to-text integration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationConfig {
    /// Shell command to run. Must print the transcript to stdout.
    pub command: String,
    /// How to apply the resulting transcript.
    pub mode: crate::protocol::TranscriptMode,
    /// Optional in-app hotkey to trigger dictation.
    pub key: String,
    /// Maximum time to wait for the command to finish (0 = no timeout).
    pub timeout_secs: u64,
    /// Personal names or terms sent as recognition context to built-in voice
    /// transcription. Appended to the built-in vocabulary every user gets
    /// (Jcode names plus common coding agent terms), for this user only.
    pub vocabulary: Vec<String>,
    /// Built-in voice input: optional shell command that records the
    /// microphone and prints raw mono 16 kHz s16le PCM to stdout. Empty means
    /// auto-detect (pw-record, parecord, arecord, rec, ffmpeg).
    pub recorder: String,
    /// Keyboards `jcode companion` watches for Copilot-key push-to-talk
    /// (Linux evdev nodes, preferably stable `/dev/input/by-id/...` paths).
    /// Empty disables the companion's global voice listener.
    pub global_devices: Vec<std::path::PathBuf>,
    /// Show live voice input (waveform and streaming transcript) inside the
    /// input box. False puts it in the status line instead.
    pub composer_preview: bool,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            command: String::new(),
            mode: crate::protocol::TranscriptMode::Send,
            key: "off".to_string(),
            timeout_secs: 90,
            vocabulary: Vec::new(),
            recorder: String::new(),
            global_devices: Vec::new(),
            composer_preview: true,
        }
    }
}
