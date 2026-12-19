// Purpose: Combine provider, agent, cloud, server and client settings into the serialized configuration.
// Invariants: Preserve Desktop tables through saves and keep cloud access bounded by an unsigned duration.
// Outbound module/file tree:
// crates/jcode-base/src/config/schema.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/tools.rs
// ├── crates/jcode-base/src/config/voice.rs
// ├── external: serde [runtime]
// ├── external: std [runtime]
// └── external: toml [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/config/schema.rs
// └── crates/jcode-base/src/config.rs
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Scoped local resource bridge policy. Zero disables access.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudConfig {
    pub local_access_seconds: u32,
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self {
            local_access_seconds: 86_400,
        }
    }
}

#[cfg(test)]
mod cloud_config_tests {
    use super::*;

    #[test]
    fn cloud_access_defaults_and_overrides() {
        let defaults: Config = toml::from_str("").unwrap();
        assert_eq!(defaults.cloud.local_access_seconds, 86400);
        for seconds in [0, 900, 172800] {
            let config: Config =
                toml::from_str(&format!("[cloud]\nlocal_access_seconds = {seconds}")).unwrap();
            assert_eq!(config.cloud.local_access_seconds, seconds);
        }
        assert!(toml::from_str::<Config>("[cloud]\nlocal_access_seconds = -1").is_err());
    }
}

/// Main configuration struct
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    /// Local resource access after cloud handoff.
    pub cloud: CloudConfig,
    /// Idle session memory hibernation policy.
    pub session: SessionConfig,

    /// Daemon behavior for autonomous wake requests.
    pub server: ServerConfig,

    /// Keybinding configuration
    pub keybindings: KeybindingsConfig,

    /// External dictation / speech-to-text integration
    pub dictation: DictationConfig,

    /// Experimental voice replies. Models and synthesis services remain external.
    pub jarvis: JarvisConfig,

    /// Display/UI configuration
    pub display: DisplayConfig,

    /// Feature toggles
    pub features: FeatureConfig,

    /// Web search tool configuration
    pub websearch: WebSearchConfig,

    /// Built-in tool exposure configuration
    pub tools: ToolConfig,

    /// Agent Client Protocol adapter configuration
    pub acp: AcpConfig,

    /// Auth trust / consent configuration
    pub auth: AuthConfig,

    /// Provider configuration
    pub provider: ProviderConfig,

    /// Named provider profiles, keyed by profile name.
    ///
    /// Example:
    /// [providers.my-gateway]
    /// type = "openai-compatible"
    /// base_url = "https://llm.example.com/v1"
    /// api_key_env = "MY_GATEWAY_API_KEY"
    pub providers: BTreeMap<String, NamedProviderConfig>,

    /// Agent-specific model defaults
    pub agents: AgentsConfig,

    /// Terminal window/pane spawning configuration
    pub terminal: TerminalConfig,

    /// Lifecycle hooks (external commands at turn/session/tool boundaries)
    pub hooks: HooksConfig,

    /// Ambient mode configuration
    pub ambient: AmbientConfig,

    /// Safety / notification configuration
    pub safety: SafetyConfig,

    /// Desktop notifications for interactive sessions (e.g. turn completion)
    pub notifications: NotificationsConfig,

    /// WebSocket gateway configuration (for iOS/web clients)
    pub gateway: GatewayConfig,

    /// Compaction configuration
    pub compaction: CompactionConfig,

    /// Power-management configuration (prevent sleep while streaming)
    pub power: PowerConfig,

    /// `jcode companion`: per-login helper for desktop effects.
    pub companion: CompanionConfig,

    /// macOS menu bar session indicator
    pub menubar: MenubarConfig,

    /// Auto-review configuration
    pub autoreview: AutoReviewConfig,

    /// Auto-judge configuration
    pub autojudge: AutoJudgeConfig,

    /// Global "launch a new jcode" hotkeys (macOS). Baked once by auto-import.
    pub launch_hotkeys: LaunchHotkeysConfig,

    /// Self-development mode configuration (`[selfdev]`).
    #[serde(default, skip_serializing_if = "SelfDevConfig::is_default")]
    pub selfdev: SelfDevConfig,

    /// `[desktop.*]` tables owned by Jcode Desktop (voice, workspace,
    /// appearance, ...). The CLI never interprets them, but it must round-trip
    /// them verbatim so a CLI settings save never wipes Desktop preferences.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop: Option<toml::Table>,
}

/// Self-development mode configuration (`[selfdev]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelfDevConfig {
    /// Enable maintainer-only self-dev workflow (prerelease publishing, Discord UI diffs, release notes).
    pub maintainer: bool,
}

impl SelfDevConfig {
    pub fn is_default(&self) -> bool {
        !self.maintainer
    }
}

/// Controls who owns autonomous wake execution.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WakeMode {
    /// The daemon starts idle turns and interrupts running turns itself.
    #[default]
    Internal,
    /// The daemon emits a wake request and leaves turn scheduling to its operator.
    External,
}

impl WakeMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "internal" => Some(Self::Internal),
            "external" => Some(Self::External),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    /// Ownership model for autonomous wake requests.
    pub wake_mode: WakeMode,
    /// Send mobile push notifications through the Jcode API when an account
    /// key is available. `None` means enabled; set `false` to opt out.
    pub mobile_push: Option<bool>,
}
