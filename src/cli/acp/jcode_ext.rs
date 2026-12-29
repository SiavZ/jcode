// Purpose: Announce the _jcode ACP extension, record the client opt-in and hold its shared types.
// Invariants: Notifications reach only clients that opted in during initialize.
// Outbound module/file tree:
// src/cli/acp/jcode_ext.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/acp.rs
// ├── src/cli/acp/control.rs
// ├── src/cli/acp/jcode_ext/background_tasks.rs
// ├── src/cli/acp/jcode_ext/observer.rs
// ├── src/cli/acp/jcode_ext/steering.rs
// ├── src/cli/acp/jcode_ext/usage_windows.rs
// └── src/cli/acp/jcode_ext/worker_history.rs
use super::*;

mod background_tasks;
mod observer;
mod steering;
mod usage_windows;
mod worker_history;

pub(super) use background_tasks::background_task;
use observer::Observer;
pub(super) use observer::async_agent_id;
use steering::SteerState;
#[cfg(test)]
pub(super) use usage_windows::account_usage;
#[cfg(test)]
pub(super) use worker_history::stored_history;

pub(super) const STEER: &str = "steer";
pub(super) const SUBAGENTS: &str = "subagents";
pub(super) const BACKGROUND_TASKS: &str = "background_tasks";
pub(super) const USAGE: &str = "usage";
/// When each daemon turn runs, waits and ends; see `turn_signal`.
pub(super) const TURNS: &str = "turns";
/// Marker only: `PromptResponse.usage.inputTokens` excludes cached tokens on every provider.
const UNCACHED_PROMPT_USAGE: &str = "uncached_prompt_usage";
const EXTENSIONS: [&str; 6] = [
    STEER,
    SUBAGENTS,
    BACKGROUND_TASKS,
    USAGE,
    TURNS,
    UNCACHED_PROMPT_USAGE,
];
const VERSION: u64 = 1;

/// Tool names whose call runs a subagent: jcode's `/subagent` and Claude Code's Task/Agent.
/// Matched ignoring case, like the event mapper's tool kinds, so both name the same call.
const SUBAGENT_TOOLS: [&str; 3] = ["subagent", "Task", "Agent"];

pub(super) fn is_subagent_tool(name: &str) -> bool {
    SUBAGENT_TOOLS
        .iter()
        .any(|tool| tool.eq_ignore_ascii_case(name))
}

/// Announce the extension under `agentCapabilities._meta.jcode`, next to any
/// profile metadata already there.
pub(super) fn announce(capabilities: &mut Value, profile: AcpProfile) {
    let jcode = &mut capabilities["_meta"]["jcode"];
    if jcode.is_null() {
        *jcode = json!({"profile": profile.as_str()});
    }
    jcode["extensionVersion"] = json!(VERSION);
    if jcode.get("extensions").is_none() {
        jcode["extensions"] = json!([]);
    }
    let list = &mut jcode["extensions"];
    if let Some(list) = list.as_array_mut() {
        list.extend(EXTENSIONS.iter().map(|name| json!(name)));
    }
}

/// Extensions the client listed in `clientCapabilities._meta.jcode.extensions`.
pub(super) fn opted_in(params: &Value) -> Vec<String> {
    params
        .pointer("/clientCapabilities/_meta/jcode/extensions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| EXTENSIONS.contains(name))
        .map(str::to_owned)
        .collect()
}

#[derive(Default)]
pub(super) struct SessionExt {
    steer: Mutex<SteerState>,
    observer: Arc<std::sync::Mutex<Observer>>,
}

/// One notification: the extension that gates it, its method and params.
type Note = (&'static str, &'static str, Value);

/// Send `request` on a connection of its own and return what `pick` makes of
/// the first reply it accepts, so no session's event stream is read twice.
pub(super) async fn one_shot_request<T>(
    request: &Request,
    mut pick: impl FnMut(ServerEvent) -> Option<Result<T>>,
) -> Result<T> {
    let stream = crate::server::connect_socket(&crate::server::socket_path())
        .await
        .map_err(|error| error.context(session_close::ConnectFailed))?;
    let (reader, mut writer) = stream.into_split();
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    let mut reader = BufReader::new(reader);
    tokio::time::timeout(control::CONTROL_TIMEOUT, async {
        loop {
            line.clear();
            if reader.read_line(&mut line).await? == 0 {
                anyhow::bail!("Jcode daemon closed the connection");
            }
            let Ok(event) = serde_json::from_str::<ServerEvent>(&line) else {
                continue;
            };
            if let Some(result) = pick(event) {
                return result;
            }
        }
    })
    .await
    .context("Jcode daemon did not answer in time")?
}

/// `data` for a JSON-RPC error that ends a prompt, when the daemon classified
/// it as a usage or rate limit.
pub(super) fn rate_limit_data(
    retry_after_secs: Option<u64>,
    server_resumes: bool,
) -> Option<Value> {
    let retry = retry_after_secs?;
    let resets_at = chrono::Utc::now() + chrono::Duration::seconds(retry as i64);
    Some(json!({"jcode":{"kind":"usage_limit","retryAfterSecs":retry,
        "resetsAt":resets_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "serverResumes":server_resumes}}))
}

impl AcpRuntime {
    pub(super) fn ext_enabled(&self, extension: &str) -> bool {
        self.jcode_ext
            .get()
            .is_some_and(|list| list.iter().any(|name| name == extension))
    }

    pub(super) async fn write_ext_notes(&self, notes: Vec<Note>) -> Result<()> {
        for (extension, method, params) in notes {
            if self.ext_enabled(extension) {
                self.write_notification(method, params).await?;
            }
        }
        Ok(())
    }
}
