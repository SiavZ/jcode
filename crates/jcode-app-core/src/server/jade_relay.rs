// Purpose: Read Jade opt-ins, authenticate requests and prepare resumable local sessions for launch events.
// Invariants: Require an enabled relay, endpoint and token. Keep session replies and device launches independently configurable.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/jade_relay/delivery.rs
// ├── crates/jcode-app-core/src/server/jade_relay/launcher.rs
// ├── crates/jcode-app-core/src/server/jade_relay/listener.rs
// ├── crates/jcode-app-core/src/server/jade_relay/startup.rs
// ├── crates/jcode-app-core/src/server/jade_relay_tests.rs
// ├── crates/jcode-app-core/src/server/jade_relay_text.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/session_launch.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/jade_relay/delivery.rs
// ├── crates/jcode-app-core/src/server/jade_relay/launcher.rs
// ├── crates/jcode-app-core/src/server/jade_relay/listener.rs
// ├── crates/jcode-app-core/src/server/jade_relay/startup.rs
// ├── crates/jcode-app-core/src/server/jade_relay_tests.rs
// └── crates/jcode-app-core/src/server/maintenance.rs
use super::state::{
    SessionControlHandle, SessionInterruptQueues, queue_soft_interrupt_for_session,
};
use super::{SessionAgents, SwarmMember};
use crate::config::SafetyConfig;
use crate::session::Session;
use anyhow::{Context, Result};
use jcode_agent_runtime::{InterruptSignal, SoftInterruptSource};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

const RELAY_LONG_POLL_SECONDS: u32 = 20;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);
const ERROR_BACKOFF: Duration = Duration::from_secs(10);
const LAUNCH_SESSION_WAIT: Duration = Duration::from_secs(45);
const MAX_RESPONSE_CHARS: usize = 12_000;
const CANCEL_SIGNAL_RESET: Duration = Duration::from_secs(5);

type SessionCancelSignals = Arc<RwLock<HashMap<String, InterruptSignal>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct RelayApiConfig {
    api_base: String,
    token: String,
    token_id: Option<String>,
    user_id: Option<String>,
    device_id: String,
}

impl RelayApiConfig {
    fn from_safety(safety: &SafetyConfig) -> Option<Self> {
        if !safety.jade_relay_enabled {
            return None;
        }
        let api_base = non_empty(safety.jade_relay_api_base.as_deref())?;
        let token = non_empty(safety.jade_relay_token.as_deref())?;
        Some(Self {
            api_base: normalize_api_base(api_base),
            token: token.to_string(),
            token_id: non_empty(safety.jade_relay_token_id.as_deref()).map(str::to_string),
            user_id: non_empty(safety.jade_relay_user_id.as_deref()).map(str::to_string),
            device_id: default_device_id(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.api_base, path.trim_start_matches('/'))
    }

    fn auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let mut req = req.header("Authorization", format!("Bearer {}", self.token));
        if let Some(token_id) = &self.token_id {
            req = req.header("x-jade-token-id", token_id);
        }
        req
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RelayListenerConfig {
    api: RelayApiConfig,
    session_id: String,
    process_existing_prompts: bool,
}

impl RelayListenerConfig {
    fn from_safety(safety: &SafetyConfig) -> Option<Self> {
        if !safety.jade_relay_reply_enabled {
            return None;
        }
        let api = RelayApiConfig::from_safety(safety)?;
        let session_id = non_empty(safety.jade_relay_session_id.as_deref())?;
        Some(Self {
            api,
            session_id: session_id.to_string(),
            process_existing_prompts: env_flag("JCODE_JADE_RELAY_PROCESS_EXISTING_PROMPTS"),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RelayLaunchConfig {
    api: RelayApiConfig,
    default_working_dir: Option<String>,
}

impl RelayLaunchConfig {
    fn from_safety(safety: &SafetyConfig) -> Option<Self> {
        if !safety.jade_relay_launch_enabled {
            return None;
        }
        Some(Self {
            api: RelayApiConfig::from_safety(safety)?,
            default_working_dir: non_empty(safety.jade_relay_launch_working_dir.as_deref())
                .map(str::to_string),
        })
    }
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn env_flag(name: &str) -> bool {
    jcode_env::var(name)
        .ok()
        .map(|value| {
            let trimmed = value.trim();
            !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
        })
        .unwrap_or(false)
}

fn normalize_api_base(api_base: &str) -> String {
    let trimmed = api_base.trim();
    if trimmed.ends_with('/') {
        trimmed.to_string()
    } else {
        format!("{trimmed}/")
    }
}

fn session_command_event_types_param() -> String {
    "types=prompt,cancel".to_string()
}

fn default_device_id() -> String {
    if let Ok(value) = jcode_env::var("JCODE_JADE_RELAY_DEVICE_ID")
        && !value.trim().is_empty()
    {
        return value.trim().to_string();
    }
    let host = jcode_env::var("HOSTNAME")
        .or_else(|_| jcode_env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "device".to_string());
    format!("jcode-{host}")
}

pub(super) mod delivery;
mod launcher;
mod listener;
mod startup;
pub(super) use delivery::deliver_to_launched_session;
use delivery::deliver_to_session;
use launcher::RelayLauncherClient;
use listener::RelayClient;
pub(super) use startup::spawn_if_configured;

async fn ensure_success(response: reqwest::Response, action: &str) -> Result<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await.unwrap_or_else(|error| {
        crate::logging::debug(&format!("Jade response body unavailable: {error}"));
        String::new()
    });
    anyhow::bail!("jade relay {action} failed ({status}): {body}")
}

fn add_user_id(body: &mut serde_json::Value, user_id: Option<&str>) {
    if let Some(user_id) = user_id
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert(
            "user_id".to_string(),
            serde_json::Value::String(user_id.to_string()),
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LaunchRequest {
    text: String,
    working_dir: Option<String>,
    model: Option<String>,
    provider_key: Option<String>,
    selfdev: bool,
}

impl LaunchRequest {
    fn from_event(event: &RelayEvent, default_working_dir: Option<&str>) -> Result<Self> {
        let data = event.data.as_ref();
        let text = event.text.clone().unwrap_or_default();
        let working_dir = data_string(data, "working_dir")
            .or_else(|| data_string(data, "cwd"))
            .or_else(|| default_working_dir.map(str::to_string));
        let model = data_string(data, "model");
        let provider_key = provider_key_for_launch_model(
            model.as_deref(),
            data_string(data, "provider")
                .or_else(|| data_string(data, "provider_key"))
                .as_deref(),
        );
        Ok(Self {
            text,
            working_dir,
            model,
            provider_key,
            selfdev: data_bool(data, "selfdev"),
        })
    }
}

fn data_string(data: Option<&serde_json::Value>, key: &str) -> Option<String> {
    data.and_then(|value| value.get(key))
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn data_bool(data: Option<&serde_json::Value>, key: &str) -> bool {
    data.and_then(|value| value.get(key))
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

fn provider_key_for_launch_model(
    model: Option<&str>,
    provider_key_override: Option<&str>,
) -> Option<String> {
    if let Some(provider_key) = provider_key_override
        .map(str::trim)
        .filter(|provider_key| !provider_key.is_empty())
    {
        return Some(provider_key.to_string());
    }

    let model = model?.trim();
    if model.is_empty() {
        return None;
    }
    if let Some((prefix, _rest)) = model.split_once(':') {
        let prefix = prefix.trim();
        if crate::provider::provider_from_model_key(prefix).is_some()
            || crate::provider_catalog::resolve_openai_compatible_profile_selection(prefix)
                .is_some()
            || crate::config::config().providers.contains_key(prefix)
        {
            return Some(prefix.to_string());
        }
    }
    crate::provider::provider_for_model(model).map(str::to_string)
}

fn create_launch_session(request: &LaunchRequest) -> Result<(String, PathBuf)> {
    let cwd = request
        .working_dir
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    if !cwd.is_dir() {
        anyhow::bail!("launch working_dir is not a directory: {}", cwd.display());
    }

    let mut session = Session::create(None, Some("Jade relay launch".to_string()));
    session.working_dir = Some(cwd.display().to_string());
    if let Some(model) = &request.model {
        session.model = Some(model.clone());
    }
    if let Some(provider_key) = &request.provider_key {
        session.provider_key = Some(provider_key.clone());
    }
    if request.selfdev {
        session.set_canary("self-dev");
    }
    session.save()?;
    Ok((session.id.clone(), cwd))
}

fn spawn_launch_window(
    session_id: &str,
    cwd: &Path,
    selfdev_requested: bool,
    provider_key: Option<&str>,
) -> Result<bool> {
    let exe = crate::build::client_update_candidate(selfdev_requested)
        .map(|(path, _label)| path)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("jcode"));
    let context = crate::session_launch::SessionSpawnContext::kind("jade-relay");
    if selfdev_requested {
        crate::session_launch::spawn_selfdev_in_new_terminal_with_context(
            &exe,
            session_id,
            cwd,
            provider_key,
            &context,
        )
    } else {
        crate::session_launch::spawn_resume_in_new_terminal_with_context(
            &exe,
            session_id,
            cwd,
            provider_key,
            &context,
        )
    }
}

async fn wait_for_live_session(
    session_id: &str,
    sessions: &SessionAgents,
    timeout: Duration,
) -> Result<()> {
    let started = Instant::now();
    loop {
        if sessions.read().await.contains_key(session_id) {
            return Ok(());
        }
        if started.elapsed() >= timeout {
            anyhow::bail!(
                "session '{session_id}' did not connect within {}s",
                timeout.as_secs()
            );
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[derive(Debug, serde::Deserialize)]
struct RelayEventsResponse {
    #[serde(default)]
    events: Vec<RelayEvent>,
    #[serde(default)]
    next_after: i64,
}

#[derive(Debug, serde::Deserialize)]
struct RelayEvent {
    #[serde(default)]
    seq: i64,
    #[serde(default, rename = "type")]
    event_type: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    data: Option<serde_json::Value>,
}

impl RelayEvent {
    fn event_type(&self) -> &str {
        if self.event_type.trim().is_empty() {
            "prompt"
        } else {
            self.event_type.trim()
        }
    }
}

#[path = "jade_relay_text.rs"]
mod text;
use text::{truncate_chars, urlencoding_encode};

#[cfg(test)]
#[path = "jade_relay_tests.rs"]
mod tests;
