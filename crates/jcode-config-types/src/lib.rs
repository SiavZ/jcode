// Purpose: Expose configuration sections and define feature, ambient, notification, gateway and launch preferences.
// Invariants: Keep ambient work and gateway access opt-in. Preserve the distinction between unset and disabled launch hotkeys.
// Outbound module/file tree:
// crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-config-types/src/claude_code.rs
// ├── crates/jcode-config-types/src/compaction.rs
// ├── crates/jcode-config-types/src/display.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-config-types/src/exhausted_usage_failover_tests.rs
// ├── crates/jcode-config-types/src/keybindings.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-config-types/src/menubar.rs
// ├── crates/jcode-config-types/src/power.rs
// ├── crates/jcode-config-types/src/provider.rs
// ├── crates/jcode-config-types/src/reasoning_display_defaults_tests.rs
// ├── crates/jcode-config-types/src/serde_lenient.rs
// ├── crates/jcode-config-types/src/session.rs
// ├── crates/jcode-config-types/src/terminal.rs
// ├── crates/jcode-config-types/src/update_policy.rs
// ├── crates/jcode-config-types/src/web_search.rs
// ├── external: serde [runtime]
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/jade_relay/startup.rs
// ├── crates/jcode-app-core/src/server/jade_relay_tests.rs
// ├── crates/jcode-app-core/src/session_commands/compaction.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/default_file.rs
// ├── crates/jcode-base/src/config/env_overrides/services.rs
// ├── crates/jcode-base/src/config_color_tests.rs
// ├── crates/jcode-base/src/config_tests/reload.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/session/render/final_text_tests.rs
// ├── crates/jcode-base/src/session/render/history.rs
// ├── crates/jcode-base/tests/launch_hotkeys_roundtrip.rs
// ├── crates/jcode-config-types/src/display.rs
// ├── crates/jcode-setup-hints/src/keymap/conflicts.rs
// ├── crates/jcode-setup-hints/src/keymap/conflicts/tests.rs
// ├── crates/jcode-setup-hints/src/keymap/report.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys/tests.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/macos_terminal.rs
// ├── crates/jcode-setup-hints/src/notices.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests/fixtures.rs
// ├── crates/jcode-setup-hints/src/windows_bindings.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/session_picker/time_labels.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/resume_canvas.rs
// └── crates/jcode-tui/src/tui/ui_tests/prepare/batch_tools.rs
#![deny(unsafe_code)]
use serde::{Deserialize, Serialize};

mod claude_code;
pub use claude_code::{
    CLAUDE_CODE_BIN_ENV, CLAUDE_CODE_DEFAULT_BINARY, CLAUDE_CODE_DEFAULT_INSTANCE_ID,
    ClaudeCodeConfig, ClaudeCodeInstanceConfig, is_valid_claude_code_instance_id,
};
mod display;
mod update_policy;
pub use update_policy::{CrossProviderFailoverMode, UpdateChannel};
mod menubar;
mod power;
mod session;
pub use session::{HibernationMode, SessionConfig};
pub use {
    display::{DisplayConfig, InfoWidgetLayout, ResumeOpenElsewhere, ResumeTimeMode},
    menubar::MenubarConfig,
    power::PowerConfig,
};
pub mod keybindings;
mod serde_lenient;
pub use keybindings::{
    KEYBINDING_DEFAULTS, KeybindingDefault, KeybindingIssue, KeybindingIssueKind,
    KeybindingPlatform, KeybindingProvenance, PlatformDefault, default_binding, default_binding_or,
    keybinding_default, keybinding_defaults_report, validate_keybinding_defaults,
};

#[path = "lib_agents_defaults.rs"]
mod agents_defaults;
mod compaction;
mod display_modes;
mod provider;
mod terminal;
pub use agents_defaults::{AgentsConfig, SwarmSpawnMode};
pub use compaction::*;
pub use display_modes::*;
pub use provider::*;
pub use terminal::*;

fn default_true() -> bool {
    true
}

/// Runtime feature toggles
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FeatureConfig {
    /// Check for and install jcode updates during startup (default: true).
    /// Set this to false for the persistent equivalent of `--no-update`.
    pub check_updates: bool,
    /// Enable memory retrieval/extraction features (default: true)
    pub memory: bool,
    /// Enable swarm coordination features (default: true)
    pub swarm: bool,
    /// Enable Mermaid rendering and Mermaid-specific model guidance (default: true)
    pub mermaid: bool,
    /// Default state of auto-poke (automatic follow-up when the model stops with
    /// incomplete todos). `/poke on` / `/poke off` still override this per session
    /// (default: true)
    pub auto_poke: bool,
    /// Opt in to automatic todo quality reviews (weak-point digests, confidence,
    /// spike, ownership, long-session). Requires auto-poke. Default: false.
    pub todo_gate_digest: bool,
    /// Show hypothetical disabled-gate findings in todo completion reports (default: false).
    /// Display only: does not enable gates or follow-up turns.
    pub todo_gate_diagnostics: bool,
    /// Inject timestamps into user messages and tool results sent to the model (default: true)
    pub message_timestamps: bool,
    /// Persist auto-recalled memory injections into normal session history instead of sending
    /// them as request-only ephemeral suffix messages (default: false)
    pub persist_memory_injections: bool,
    /// In-chat notice for each meaningful KV cache miss (low/zero reads, route,
    /// expiry, harness prefix changes). First fills and missing telemetry are not
    /// misses. Unexplained harness changes warn, others inform (default: true).
    pub kv_cache_miss_notices: bool,
    /// Update channel: "stable" (default), "preview" (v1 previews), or "main" (latest commits).
    pub update_channel: UpdateChannel,
    /// Run sessions on the serverless runtime. `None` = never chose (off).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serverless: Option<bool>,
}

impl Default for FeatureConfig {
    fn default() -> Self {
        Self {
            check_updates: true,
            memory: true,
            swarm: true,
            mermaid: true,
            auto_poke: true,
            todo_gate_digest: false,
            todo_gate_diagnostics: false,
            message_timestamps: true,
            persist_memory_injections: false,
            kv_cache_miss_notices: true,
            update_channel: UpdateChannel::default(),
            serverless: None,
        }
    }
}

mod web_search;
pub use web_search::*;

/// Ambient mode configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AmbientConfig {
    /// Enable ambient mode (default: false)
    pub enabled: bool,
    /// Provider override (default: auto-select)
    pub provider: Option<String>,
    /// Model override (default: provider's strongest)
    pub model: Option<String>,
    /// Allow API key usage (default: false, only OAuth)
    pub allow_api_keys: bool,
    /// Daily token budget when using API keys
    pub api_daily_budget: Option<u64>,
    /// Minimum interval between cycles in minutes (default: 5)
    pub min_interval_minutes: u32,
    /// Maximum interval between cycles in minutes (default: 120)
    pub max_interval_minutes: u32,
    /// Pause ambient when user has active session (default: true)
    pub pause_on_active_session: bool,
    /// Enable proactive work vs garden-only (default: true)
    pub proactive_work: bool,
    /// Proactive work branch prefix (default: "ambient/")
    pub work_branch_prefix: String,
    /// Show ambient cycle in a terminal window (default: true)
    pub visible: bool,
}

impl Default for AmbientConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: None,
            model: None,
            allow_api_keys: false,
            api_daily_budget: None,
            min_interval_minutes: 5,
            max_interval_minutes: 120,
            pause_on_active_session: true,
            proactive_work: true,
            work_branch_prefix: "ambient/".to_string(),
            visible: true,
        }
    }
}

/// Desktop notification configuration for interactive sessions.
///
/// Unlike `[safety]` (ambient-mode ntfy/email/channel notifications), this
/// section controls lightweight local desktop notifications for the normal
/// interactive TUI, e.g. "agent finished a long turn".
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationsConfig {
    /// Send a desktop notification when an agent turn completes (default: true).
    /// Notifications fire only for long turns (see thresholds below) and, by
    /// default, only while the terminal window is unfocused.
    pub turn_complete: bool,
    /// Minimum turn duration, in seconds, before a completed turn notifies
    /// (default: 120).
    pub turn_complete_min_secs: u64,
    /// Lower duration threshold, in seconds, used when the session has todos
    /// recorded, since todos indicate longer task-style work (default: 30).
    pub turn_complete_todo_min_secs: u64,
    /// Only notify while the terminal window is unfocused (default: true).
    /// Requires a terminal that reports focus events (most modern terminals).
    pub turn_complete_only_when_unfocused: bool,
    /// macOS Notification Center sound name played on turn completion
    /// (e.g. "Glass", "Ping", "Hero"). Empty string disables the sound.
    /// Ignored on non-macOS platforms. Default: "Glass".
    pub turn_complete_sound: String,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            turn_complete: true,
            turn_complete_min_secs: 120,
            turn_complete_todo_min_secs: 30,
            turn_complete_only_when_unfocused: true,
            turn_complete_sound: "Glass".to_string(),
        }
    }
}

/// Safety system & notification configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyConfig {
    /// ntfy.sh topic name (required for push notifications)
    pub ntfy_topic: Option<String>,
    /// ntfy.sh server URL (default: https://ntfy.sh)
    pub ntfy_server: String,
    /// Enable desktop notifications via notify-send (default: true)
    pub desktop_notifications: bool,
    /// Enable email notifications (default: false)
    pub email_enabled: bool,
    /// Email recipient
    pub email_to: Option<String>,
    /// SMTP host (e.g. smtp.gmail.com)
    pub email_smtp_host: Option<String>,
    /// SMTP port (default: 587)
    pub email_smtp_port: u16,
    /// Email sender address
    pub email_from: Option<String>,
    /// SMTP password (prefer JCODE_SMTP_PASSWORD env var)
    pub email_password: Option<String>,
    /// IMAP host for receiving email replies (e.g. imap.gmail.com)
    pub email_imap_host: Option<String>,
    /// IMAP port (default: 993)
    pub email_imap_port: u16,
    /// Enable email reply → agent directive feature (default: false)
    pub email_reply_enabled: bool,
    /// Enable Telegram notifications (default: false)
    pub telegram_enabled: bool,
    /// Telegram bot token (from @BotFather)
    pub telegram_bot_token: Option<String>,
    /// Telegram chat ID to send messages to
    pub telegram_chat_id: Option<String>,
    /// Enable Telegram reply → agent directive feature (default: false)
    pub telegram_reply_enabled: bool,
    /// Enable Discord notifications (default: false)
    pub discord_enabled: bool,
    /// Discord bot token
    pub discord_bot_token: Option<String>,
    /// Discord channel ID to send messages to
    pub discord_channel_id: Option<String>,
    /// Discord bot user ID (for filtering own messages in polling)
    pub discord_bot_user_id: Option<String>,
    /// Enable Discord reply → agent directive feature (default: false)
    pub discord_reply_enabled: bool,
    /// Enable the Jade cloud relay channel (remote control via cloud mailbox, default: false)
    pub jade_relay_enabled: bool,
    /// Jade relay API base URL (e.g. https://...lambda-url.us-east-1.on.aws/)
    pub jade_relay_api_base: Option<String>,
    /// Jade relay bearer token (prefer JCODE_JADE_RELAY_TOKEN env var)
    pub jade_relay_token: Option<String>,
    /// Jade relay token id header (x-jade-token-id), used for fast token lookup
    pub jade_relay_token_id: Option<String>,
    /// Jade relay user id (channel scope; defaults to the token's user when omitted)
    pub jade_relay_user_id: Option<String>,
    /// Jade relay session id to bind this laptop's listener to (the channel = user_id/session_id)
    pub jade_relay_session_id: Option<String>,
    /// Enable Jade relay prompt → agent directive feature (default: false)
    pub jade_relay_reply_enabled: bool,
    /// Enable Jade relay device launch commands that open headed local sessions (default: false)
    pub jade_relay_launch_enabled: bool,
    /// Default working directory for remotely launched headed sessions
    pub jade_relay_launch_working_dir: Option<String>,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            ntfy_topic: None,
            ntfy_server: "https://ntfy.sh".to_string(),
            desktop_notifications: true,
            email_enabled: false,
            email_to: None,
            email_smtp_host: None,
            email_smtp_port: 587,
            email_from: None,
            email_password: None,
            email_imap_host: None,
            email_imap_port: 993,
            email_reply_enabled: false,
            telegram_enabled: false,
            telegram_bot_token: None,
            telegram_chat_id: None,
            telegram_reply_enabled: false,
            discord_enabled: false,
            discord_bot_token: None,
            discord_channel_id: None,
            discord_bot_user_id: None,
            discord_reply_enabled: false,
            jade_relay_enabled: false,
            jade_relay_api_base: None,
            jade_relay_token: None,
            jade_relay_token_id: None,
            jade_relay_user_id: None,
            jade_relay_session_id: None,
            jade_relay_reply_enabled: false,
            jade_relay_launch_enabled: false,
            jade_relay_launch_working_dir: None,
        }
    }
}

/// WebSocket gateway configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GatewayConfig {
    /// Enable the WebSocket gateway (default: false)
    pub enabled: bool,
    /// TCP port to listen on (default: 7643)
    pub port: u16,
    /// Bind address (default: 0.0.0.0)
    pub bind_addr: String,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 7643,
            bind_addr: "0.0.0.0".to_string(),
        }
    }
}

/// A single global launch hotkey: a chord plus the directory it opens jcode in.
///
/// `dir` is usually an absolute path, but a few sentinels keep dynamic targets
/// working without rewriting config on every launch:
/// - `$HOME` -> the user's home directory.
/// - `$LAST_DIR` -> the most recent non-home project directory jcode ran in.
/// - `$LAST_REPO` -> the most recent jcode repo (for self-dev).
///
/// `self_dev = true` opens the directory as a self-dev session (passes the
/// `self-dev` subcommand). `label` is an optional human name used in notices.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LaunchHotkeyEntry {
    /// jcode-style chord string, e.g. `cmd+;`, `cmd+[`, `cmd+shift+'`.
    pub chord: String,
    /// Directory to open (absolute path or a `$HOME`/`$LAST_DIR`/`$LAST_REPO`
    /// sentinel).
    pub dir: String,
    /// Optional short label (e.g. the repo's directory name) for notices.
    #[serde(default)]
    pub label: String,
    /// Open as a self-dev session instead of a normal session.
    #[serde(default)]
    pub self_dev: bool,
}

/// Configuration for the global "launch a new jcode" hotkeys (macOS).
///
/// When `entries` is empty, jcode uses its built-in defaults (`Cmd+;` -> home,
/// `Cmd+'` -> last project, `Cmd+Shift+'` -> self-dev). Auto-import can bake a
/// richer, per-repo mapping here once: the top repo on `Cmd+;`, home on
/// `Cmd+'`, and the next repos on `Cmd+[` / `Cmd+]` / `Cmd+\`. Once baked the
/// mapping is static and does not move around as the user's activity changes.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LaunchHotkeysConfig {
    /// Whether the global launch hotkeys are installed at all. `None` means
    /// "not decided yet" (fall back to the legacy auto-install gating); `Some`
    /// is an explicit user/import choice.
    pub enabled: Option<bool>,
    /// Explicit chord -> directory mapping. Empty = use built-in defaults.
    pub entries: Vec<LaunchHotkeyEntry>,
    /// Set true once auto-import has populated `entries`, so we only bake the
    /// per-repo mapping a single time and never clobber later user edits.
    pub imported: bool,
}

#[cfg(test)]
#[path = "reasoning_display_defaults_tests.rs"]
mod reasoning_display_defaults_tests;

#[cfg(test)]
#[path = "exhausted_usage_failover_tests.rs"]
mod exhausted_usage_failover_tests;

#[cfg(test)]
mod diff_display_mode_tests {
    use super::DiffDisplayMode;

    #[test]
    fn diff_mode_cycle_keeps_inline_and_file_modes() {
        use DiffDisplayMode::*;
        let mut mode = Off;
        for expected in [Inline, FullInline, File, Off, Inline] {
            mode = mode.cycle();
            assert_eq!(mode, expected);
        }
        for mode in [Off, Inline, FullInline, File] {
            assert_eq!(mode.has_side_pane(), mode == File);
            assert_eq!(mode.is_inline(), matches!(mode, Inline | FullInline));
            assert_eq!(mode.is_full_inline(), mode == FullInline);
            assert_eq!(mode.is_file(), mode == File);
        }
    }

    #[test]
    fn diff_mode_remaining_values_round_trip() {
        for mode in [
            DiffDisplayMode::Off,
            DiffDisplayMode::Inline,
            DiffDisplayMode::FullInline,
            DiffDisplayMode::File,
        ] {
            let encoded = serde_json::to_string(&mode).unwrap();
            assert_eq!(
                serde_json::from_str::<DiffDisplayMode>(&encoded).unwrap(),
                mode
            );
        }
    }
}
