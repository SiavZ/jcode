// Purpose: Define GitHub authorization, API token and catalog payloads and cache resolved file tokens.
// Invariants: Key the cache by host, home, trust settings and CLI opt-in and keep environment tokens outside it.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot/selection.rs
// ├── crates/jcode-base/src/auth/copilot/token_files.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot_enterprise_tests.rs
// ├── crates/jcode-base/src/auth/copilot_login.rs
// ├── crates/jcode-base/src/auth/copilot_metadata.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: jcode_env [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot/selection.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests/files.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests/models.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot_enterprise_tests.rs
// ├── crates/jcode-base/src/auth/copilot_login.rs
// ├── crates/jcode-base/src/auth/copilot_login_link_tests.rs
// ├── crates/jcode-base/src/auth/copilot_metadata.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// ├── crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/tests/provider_status.rs
// ├── crates/jcode-base/src/auth/validation.rs
// ├── crates/jcode-base/src/config/config_preferences.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-base/src/provider/copilot.rs
// ├── crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-provider-copilot-runtime/src/canonical_payload_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/effort.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── src/cli/dispatch/server_lifecycle.rs
// ├── src/cli/login/scriptable/complete_device.rs
// ├── src/cli/login/scriptable/pending.rs
// ├── src/cli/login/scriptable/start.rs
// └── src/cli/provider_init/oauth_consent.rs
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

#[path = "copilot_endpoints.rs"]
mod endpoints;
pub use endpoints::CopilotEndpoints;
use endpoints::PUBLIC_GITHUB_HOST;

/// Cached GitHub token resolved from file or subprocess sources, with the
/// time it was cached. Env vars are intentionally NOT served from this cache:
/// they are cheap to read and must take effect immediately when they change.
/// The TTL bounds how long a deleted/changed credential file keeps working.
static GITHUB_TOKEN_CACHE: LazyLock<RwLock<Option<CachedGithubToken>>> =
    LazyLock::new(|| RwLock::new(None));
const GITHUB_TOKEN_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(300);
const FAILED_VALIDATION_AUTO_USE_TTL_MS: i64 = 24 * 60 * 60 * 1000;

struct CachedGithubToken {
    host: String,
    scope: CredentialCacheScope,
    token: String,
    cached_at: std::time::Instant,
}

/// Everything that decides which file token wins. A change to any of it (a new
/// home, a revoked or granted trust entry, the gh CLI opt-in) misses the cache.
#[derive(Clone, PartialEq, Eq)]
struct CredentialCacheScope {
    paths: Vec<PathBuf>,
    trusted: std::sync::Arc<(Vec<String>, Vec<String>)>,
    allow_gh_cli: bool,
}

impl CredentialCacheScope {
    fn load() -> Result<Self> {
        Ok(Self {
            paths: vec![
                crate::storage::jcode_dir()?,
                copilot_cli_dir(),
                legacy_copilot_config_dir(),
                crate::auth::external::ExternalAuthSource::OpenCode.path()?,
                crate::auth::external::ExternalAuthSource::Pi.path()?,
            ],
            trusted: crate::config::Config::trusted_external_auth_lists(),
            allow_gh_cli: allow_gh_cli_fallback(),
        })
    }

    /// Same check as `Config::external_auth_source_allowed_for_path`, against
    /// the trust snapshot this scope was keyed on.
    fn permits(&self, source: &str, path: &Path) -> bool {
        let Ok(entry) = crate::config::Config::trusted_external_auth_path_entry(source, path)
        else {
            return false;
        };
        self.trusted
            .1
            .iter()
            .any(|value| value.trim().eq_ignore_ascii_case(&entry))
    }
}

fn cached_github_token(host: &str, scope: &CredentialCacheScope) -> Option<String> {
    GITHUB_TOKEN_CACHE.read().ok().and_then(|value| {
        value.as_ref().and_then(|cached| {
            (cached.host == host
                && cached.scope == *scope
                && cached.cached_at.elapsed() < GITHUB_TOKEN_CACHE_TTL)
                .then(|| cached.token.clone())
        })
    })
}

fn cache_github_token(host: &str, scope: &CredentialCacheScope, token: &str) {
    if let Ok(mut cache) = GITHUB_TOKEN_CACHE.write() {
        *cache = Some(CachedGithubToken {
            host: host.to_string(),
            scope: scope.clone(),
            token: token.to_string(),
            cached_at: std::time::Instant::now(),
        });
    }
}

pub fn invalidate_github_token_cache() {
    if let Ok(mut cache) = GITHUB_TOKEN_CACHE.write() {
        *cache = None;
    }
}

/// VSCode's OAuth client ID for GitHub Copilot device flow.
/// This is the well-known client ID used by VS Code, OpenCode, and other tools.
pub const GITHUB_COPILOT_CLIENT_ID: &str = "Iv1.b507a08c87ecfe98";

/// GitHub endpoints for Copilot auth
pub const GITHUB_DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
pub const GITHUB_ACCESS_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
pub const COPILOT_TOKEN_URL: &str = "https://api.github.com/copilot_internal/v2/token";

/// Copilot API base URL
pub const COPILOT_API_BASE: &str = "https://api.githubcopilot.com";
pub const COPILOT_CONFIG_JSON_SOURCE_ID: &str = "copilot_config_json";
pub const COPILOT_HOSTS_AUTH_SOURCE_ID: &str = "copilot_hosts_json";
pub const COPILOT_APPS_AUTH_SOURCE_ID: &str = "copilot_apps_json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalCopilotAuthSource {
    ConfigJson,
    HostsJson,
    AppsJson,
    OpenCodeAuth,
    PiAuth,
}

impl ExternalCopilotAuthSource {
    pub fn source_id(self) -> &'static str {
        match self {
            Self::ConfigJson => COPILOT_CONFIG_JSON_SOURCE_ID,
            Self::HostsJson => COPILOT_HOSTS_AUTH_SOURCE_ID,
            Self::AppsJson => COPILOT_APPS_AUTH_SOURCE_ID,
            Self::OpenCodeAuth => crate::auth::external::OPENCODE_AUTH_JSON_SOURCE_ID,
            Self::PiAuth => crate::auth::external::PI_AUTH_JSON_SOURCE_ID,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ConfigJson => "GitHub Copilot CLI ~/.copilot/config.json",
            Self::HostsJson => "GitHub Copilot CLI hosts.json",
            Self::AppsJson => "GitHub Copilot apps.json",
            Self::OpenCodeAuth => "OpenCode auth.json",
            Self::PiAuth => "pi auth.json",
        }
    }

    pub fn path(self) -> PathBuf {
        match self {
            Self::ConfigJson => copilot_cli_dir().join("config.json"),
            Self::HostsJson => legacy_copilot_config_dir().join("hosts.json"),
            Self::AppsJson => legacy_copilot_config_dir().join("apps.json"),
            Self::OpenCodeAuth => crate::auth::external::ExternalAuthSource::OpenCode
                .path()
                .unwrap_or_default(),
            Self::PiAuth => crate::auth::external::ExternalAuthSource::Pi
                .path()
                .unwrap_or_default(),
        }
    }
}

/// Required headers for Copilot API requests
pub const EDITOR_VERSION: &str = "jcode/1.0";
pub const EDITOR_PLUGIN_VERSION: &str = "jcode/1.0";
pub const COPILOT_INTEGRATION_ID: &str = "vscode-chat";

/// Response from GitHub device code endpoint
#[derive(Debug, Deserialize)]
pub struct DeviceCodeResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// Response from GitHub access token endpoint
#[derive(Debug, Deserialize)]
pub struct AccessTokenResponse {
    pub access_token: Option<String>,
    pub token_type: Option<String>,
    pub scope: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

/// Response from Copilot token exchange endpoint
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CopilotTokenResponse {
    pub token: String,
    pub expires_at: i64,
}

/// Cached Copilot API token with expiry
#[derive(Debug, Clone)]
pub struct CopilotApiToken {
    pub token: String,
    pub expires_at: i64,
}

impl CopilotApiToken {
    pub fn is_expired(&self) -> bool {
        let now = chrono::Utc::now().timestamp();
        // Refresh 60 seconds before actual expiry
        now >= self.expires_at - 60
    }
}

fn allow_gh_cli_fallback() -> bool {
    jcode_env::var("JCODE_COPILOT_ALLOW_GH_AUTH_TOKEN")
        .ok()
        .map(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
        })
        .unwrap_or(false)
}

fn copilot_cli_dir() -> PathBuf {
    if let Ok(path) = jcode_env::var("JCODE_HOME") {
        return PathBuf::from(path).join("external").join(".copilot");
    }

    let home = jcode_env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".copilot")
}

fn legacy_copilot_config_dir() -> PathBuf {
    if let Ok(path) = jcode_env::var("JCODE_HOME") {
        return PathBuf::from(path)
            .join("external")
            .join(".config")
            .join("github-copilot");
    }

    if let Ok(xdg) = jcode_env::var("XDG_CONFIG_HOME") {
        PathBuf::from(xdg).join("github-copilot")
    } else if cfg!(windows) {
        let local_app_data = jcode_env::var("LOCALAPPDATA").unwrap_or_else(|_| {
            let home = jcode_env::var("HOME").unwrap_or_default();
            format!("{}/AppData/Local", home)
        });
        PathBuf::from(local_app_data).join("github-copilot")
    } else {
        let home = jcode_env::var("HOME").unwrap_or_default();
        PathBuf::from(home).join(".config").join("github-copilot")
    }
}

pub fn saved_hosts_path() -> PathBuf {
    legacy_copilot_config_dir().join("hosts.json")
}

#[path = "copilot_login.rs"]
mod login;
pub use login::CopilotLogin;

/// Copilot account type - determines API base URL and available models
#[derive(Debug, Clone, PartialEq)]
pub enum CopilotAccountType {
    Individual,
    Business,
    Enterprise,
    Unknown,
}

impl std::fmt::Display for CopilotAccountType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopilotAccountType::Individual => write!(f, "individual"),
            CopilotAccountType::Business => write!(f, "business"),
            CopilotAccountType::Enterprise => write!(f, "enterprise"),
            CopilotAccountType::Unknown => write!(f, "unknown"),
        }
    }
}

/// Information about the user's Copilot subscription
#[derive(Debug, Clone)]
pub struct CopilotSubscriptionInfo {
    pub account_type: CopilotAccountType,
    pub available_models: Vec<CopilotModelInfo>,
}

/// Model info from the Copilot /models endpoint
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CopilotModelInfo {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub model_picker_enabled: bool,
    #[serde(default)]
    pub supported_endpoints: Vec<String>,
    #[serde(default)]
    pub capabilities: Option<CopilotModelCapabilities>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CopilotModelCapabilities {
    #[serde(default)]
    pub limits: Option<CopilotModelLimits>,
    #[serde(default)]
    pub supports: Option<CopilotModelSupports>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CopilotModelSupports {
    /// Advertised reasoning effort levels, e.g. `["low","medium","high"]`.
    #[serde(default)]
    pub reasoning_effort: Option<Value>,
    #[serde(default)]
    pub vision: Option<bool>,
    #[serde(default)]
    pub tool_calls: Option<bool>,
    #[serde(default)]
    pub parallel_tool_calls: Option<bool>,
    #[serde(default)]
    pub streaming: Option<bool>,
    #[serde(default)]
    pub structured_outputs: Option<bool>,
    #[serde(default)]
    pub adaptive_thinking: Option<bool>,
}

#[path = "copilot_metadata.rs"]
mod metadata;

impl CopilotModelInfo {
    pub fn is_selectable(&self) -> bool {
        self.model_picker_enabled && crate::provider::copilot::is_selectable_model_id(&self.id)
    }

    /// Reasoning effort levels advertised in the catalog, lowercased.
    /// Empty when the model does not advertise any.
    pub fn reasoning_efforts(&self) -> Vec<String> {
        let Some(Value::Array(levels)) = self
            .capabilities
            .as_ref()
            .and_then(|c| c.supports.as_ref())
            .and_then(|s| s.reasoning_effort.as_ref())
        else {
            return Vec::new();
        };
        levels
            .iter()
            .filter_map(|v| v.as_str())
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CopilotModelLimits {
    #[serde(default)]
    pub max_context_window_tokens: Option<usize>,
    #[serde(default)]
    pub max_output_tokens: Option<usize>,
    #[serde(default)]
    pub max_prompt_tokens: Option<usize>,
    #[serde(default)]
    pub max_non_streaming_output_tokens: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<CopilotModelInfo>,
}

#[path = "copilot_protocol.rs"]
mod protocol;
pub use protocol::{
    exchange_github_token, exchange_github_token_with_endpoints, fetch_available_models,
    fetch_available_models_with_endpoints, fetch_github_username,
    fetch_github_username_with_endpoints, initiate_device_flow,
    initiate_device_flow_with_endpoints, poll_for_access_token,
    poll_for_access_token_with_endpoints, verify_copilot_credentials_live,
    verify_copilot_credentials_live_default,
};
#[cfg(test)]
pub(crate) use protocol::{token_exchange_backoff_ms, token_exchange_retryable_status};

#[cfg(test)]
#[path = "copilot_auth_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "copilot_enterprise_tests.rs"]
mod enterprise_tests;

mod token_files;
#[cfg(test)]
use token_files::{
    find_host_token, load_token_from_config_json, load_token_from_json, normalize_candidate_token,
    normalize_github_host_key, select_preferred_token,
};
use token_files::{
    load_token_from_config_json_with_host, load_token_from_gh_cli, load_token_from_json_for_host,
    load_token_from_json_with_host,
};

mod credentials;
pub use credentials::*;

mod selection;
pub use selection::choose_default_model;
