// Purpose: Install owner-scoped tool overlays, compose definitions and deliver callback replies to pending calls.
// Invariants: Validate configuration before replacement, match owner and session on completion and clear pending entries on timeout or disconnect.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-app-core/src/screen_context.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/name_policy.rs
// ├── crates/jcode-app-core/src/tool/sdk_tests.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/prompting_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff_contract_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_access.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/dispatch.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/agent_tests/prompt_state.rs
// ├── crates/jcode-app-core/src/agent_tests/sdk_prompt_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/stream_events.rs
// ├── crates/jcode-app-core/src/screen_context.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/sdk_callbacks.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/tool/creation_policy_tests.rs
// ├── crates/jcode-app-core/src/tool/mcp/discovery.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/effect_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker.rs
// ├── crates/jcode-app-core/src/tool/sdk_tests.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision.rs
// ├── crates/jcode-app-core/src/tool/tests/sdk.rs
// └── crates/jcode-app-core/src/tool/tests/sdk_prompt_tests.rs
//! Session-local SDK overlays and owner-scoped callback rendezvous.
use super::*;
use crate::protocol::{ServerEvent, SessionToolConfig, SessionToolDefinition};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

#[derive(Clone)]
struct Overlay {
    config: SessionToolConfig,
    owner: String,
    sender: Option<mpsc::UnboundedSender<ServerEvent>>,
}
struct Pending {
    owner: String,
    session: String,
    tx: oneshot::Sender<Result<ToolOutput>>,
}
#[derive(Default)]
struct State {
    overlays: HashMap<String, Overlay>,
    pending: HashMap<String, Pending>,
}
static STATE: LazyLock<StdRwLock<State>> = LazyLock::new(|| StdRwLock::new(State::default()));
static NEXT_CALL: AtomicU64 = AtomicU64::new(1);

pub(crate) struct ConnectionGuard(pub String);
impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        crate::screen_context::remove_owner(&self.0);
        let mut state = STATE.write().unwrap_or_else(|e| e.into_inner());
        // Instructions are authorized only while their client is attached.
        // Tool restrictions below remain fail-closed after disconnection.
        for overlay in state.overlays.values_mut().filter(|o| o.owner == self.0) {
            overlay.config.system_prompt_append = None;
        }
        // Prompt-only overlays and temporary bridges have no built-in override
        // to protect after disconnect. Keeping them would permanently block
        // reload if their grant expires before reconnect. `all` intentionally
        // includes the empty custom-tool list of a prompt-only overlay.
        state.overlays.retain(|_, overlay| {
            !(overlay.owner == self.0
                && overlay.config.enabled.is_none()
                && overlay.config.disabled.is_empty()
                && overlay.config.custom.iter().all(|tool| {
                    matches!(
                        tool.name.as_str(),
                        "cloud_environment" | "speak" | "screen_context"
                    )
                }))
        });
        for overlay in state.overlays.values_mut().filter(|o| o.owner == self.0) {
            // Retain definitions and denies, but never fall back to a built-in override.
            overlay.sender = None;
        }
        state.pending.retain(|_, pending| pending.owner != self.0);
    }
}

#[cfg(test)]
pub(crate) fn remove_session(session: &str) {
    crate::screen_context::remove_session(session);
    let mut state = STATE.write().unwrap_or_else(|e| e.into_inner());
    state.overlays.remove(session);
    state
        .pending
        .retain(|_, pending| pending.session != session);
}

pub(crate) fn configure(
    session: &str,
    owner: &str,
    config: SessionToolConfig,
    sender: mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    // SDK callbacks bypass ordinary tool routing. Only unscoped client sessions
    // may install overlays, never hosted agent sessions or their swarm children.
    anyhow::ensure!(
        !remote_exec::reserved_worker_scope(session),
        "SDK overlays are unavailable in the hosted worker namespace"
    );
    if let Some(prompt) = &config.system_prompt_append {
        anyhow::ensure!(
            !prompt.is_empty()
                && prompt.trim() == prompt
                && prompt.len() <= 16 * 1024
                && !prompt.contains('\0'),
            "System prompt append must be nonempty, trimmed, NUL-free, and at most 16 KiB"
        );
    }
    let valid_name = |name: &str| {
        !name.is_empty()
            && name.len() <= 128
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    };
    let mut names = HashSet::new();
    for tool in &config.custom {
        anyhow::ensure!(
            valid_name(&tool.name),
            "Invalid custom tool name: {}",
            tool.name
        );
        anyhow::ensure!(
            tool.parameters.is_object()
                && tool
                    .parameters
                    .get("type")
                    .is_none_or(|kind| kind == "object"),
            "Tool parameters must be a JSON object schema"
        );
        anyhow::ensure!(
            names.insert(&tool.name),
            "Duplicate custom tool: {}",
            tool.name
        );
    }
    for name in config
        .enabled
        .iter()
        .flatten()
        .chain(config.disabled.iter())
    {
        anyhow::ensure!(valid_name(name), "Invalid tool name: {name}");
    }
    let mut state = STATE.write().unwrap_or_else(|e| e.into_inner());
    if config.enabled.is_none()
        && config.disabled.is_empty()
        && config.custom.is_empty()
        && config.system_prompt_append.is_none()
    {
        if let Some(previous) = state.overlays.get(session) {
            anyhow::ensure!(
                previous.owner == owner,
                "Session tools are owned by another client"
            );
            state.overlays.remove(session);
            state
                .pending
                .retain(|_, pending| pending.session != session);
        }
        crate::screen_context::remove_session(session);
        return Ok(());
    }
    if let Some(previous) = state.overlays.get(session) {
        anyhow::ensure!(
            previous.owner == owner || previous.sender.is_none(),
            "Session tools are owned by another client"
        );
    }
    anyhow::ensure!(
        !state.pending.values().any(|p| p.session == session),
        "Session tool callbacks are busy"
    );
    if config.system_prompt_append.is_none()
        || !config.custom.iter().any(|tool| tool.name == "speak")
    {
        crate::screen_context::remove_session(session);
    }
    state.overlays.insert(
        session.into(),
        Overlay {
            config,
            owner: owner.into(),
            sender: Some(sender),
        },
    );
    Ok(())
}

/// Screen opt-in is available only to the live Jarvis overlay owner.
pub(crate) fn owns_jarvis(session: &str, owner: &str) -> bool {
    let state = STATE.read().unwrap_or_else(|e| e.into_inner());
    state.overlays.get(session).is_some_and(|overlay| {
        overlay.owner == owner
            && overlay.sender.is_some()
            && overlay.config.system_prompt_append.is_some()
            && overlay
                .config
                .custom
                .iter()
                .any(|tool| tool.name == "speak")
    })
}

pub(crate) fn config(session: &str) -> Option<SessionToolConfig> {
    STATE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .overlays
        .get(session)
        .map(|o| o.config.clone())
}

/// These owner-scoped callbacks and tool restrictions are intentionally not
/// persisted. An automatic upgrade must not silently discard or broaden them.
pub(crate) fn has_runtime_overlays() -> bool {
    let state = STATE.read().unwrap_or_else(|e| e.into_inner());
    !state.overlays.is_empty() || !state.pending.is_empty()
}

pub(crate) fn custom(session: &str, name: &str) -> bool {
    config(session).is_some_and(|c| c.custom.iter().any(|t| t.name == name))
}

pub(crate) fn apply_definitions(
    session: &str,
    mut tools: Vec<ToolDefinition>,
) -> Vec<ToolDefinition> {
    if let Some(config) = config(session) {
        let disabled: HashSet<_> = config.disabled.into_iter().collect();
        for custom in config.custom {
            tools.retain(|t| t.name != custom.name);
            tools.push(ToolDefinition {
                name: custom.name,
                description: custom.description,
                input_schema: custom.parameters,
                defer_loading: false,
            });
        }
        tools.retain(|t| !tool_name_is_disabled(&disabled, &t.name));
    }
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    tools
}

pub(crate) fn wire_definitions(tools: Vec<ToolDefinition>) -> Vec<SessionToolDefinition> {
    tools
        .into_iter()
        .map(|t| SessionToolDefinition {
            name: t.name,
            description: t.description,
            parameters: t.input_schema,
        })
        .collect()
}

struct PendingGuard(String);
impl Drop for PendingGuard {
    fn drop(&mut self) {
        STATE
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .remove(&self.0);
    }
}

pub(crate) async fn execute(session: &str, name: &str, input: Value) -> Result<ToolOutput> {
    execute_with_timeout(session, name, input, Duration::from_secs(120), false).await
}

pub(super) async fn execute_jarvis_speech(session: &str, input: Value) -> Result<ToolOutput> {
    execute_with_timeout(session, "speak", input, Duration::from_secs(10), true).await
}

async fn execute_with_timeout(
    session: &str,
    name: &str,
    input: Value,
    timeout: Duration,
    require_jarvis: bool,
) -> Result<ToolOutput> {
    let call_id = format!("sdk-{}", NEXT_CALL.fetch_add(1, Ordering::Relaxed));
    let (tx, rx) = oneshot::channel();
    {
        let mut state = STATE.write().unwrap_or_else(|e| e.into_inner());
        let overlay = state
            .overlays
            .get(session)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("SDK tool configuration disappeared"))?;
        // Recheck the live overlay inside the same lock as owner selection.
        // A stale hosted turn cannot call a different SDK's `speak` tool.
        if require_jarvis {
            anyhow::ensure!(
                crate::jarvis_voice::mode(&overlay.config).is_some(),
                "Jarvis is not enabled"
            );
        }
        anyhow::ensure!(
            overlay.config.custom.iter().any(|tool| tool.name == name)
                && !tool_name_is_disabled(&overlay.config.disabled.iter().cloned().collect(), name),
            "SDK tool is no longer enabled: {name}"
        );
        let sender = overlay
            .sender
            .ok_or_else(|| anyhow::anyhow!("SDK tool owner disconnected"))?;
        state.pending.insert(
            call_id.clone(),
            Pending {
                owner: overlay.owner,
                session: session.into(),
                tx,
            },
        );
        if sender
            .send(ServerEvent::ToolCall {
                session_id: session.into(),
                call_id: call_id.clone(),
                name: name.into(),
                input,
            })
            .is_err()
        {
            state.pending.remove(&call_id);
            anyhow::bail!("SDK tool owner disconnected");
        }
    }
    let _guard = PendingGuard(call_id);
    // Once enqueued the owner may have executed the call. Only an explicit
    // complete() (including a reported tool error) settles it.
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(receipt)) => receipt,
        Ok(Err(_)) => Err(remote_exec::UnknownToolOutcome::new(
            "SDK tool owner disconnected before returning a result.",
        )
        .into()),
        Err(_) => Err(remote_exec::UnknownToolOutcome::new(format!(
            "SDK tool callback timed out after {timeout:?}."
        ))
        .into()),
    }
}

pub(crate) fn complete(
    owner: &str,
    session: &str,
    call_id: &str,
    output: String,
    error: Option<String>,
) -> Result<()> {
    let mut state = STATE.write().unwrap_or_else(|e| e.into_inner());
    let pending = state
        .pending
        .get(call_id)
        .ok_or_else(|| anyhow::anyhow!("Unknown or expired SDK tool call"))?;
    anyhow::ensure!(
        pending.owner == owner && pending.session == session,
        "SDK tool call belongs to another owner or session"
    );
    let pending = state
        .pending
        .remove(call_id)
        .expect("pending checked under lock");
    let result = match error {
        Some(error) => Err(anyhow::anyhow!("{error}")),
        None => Ok(ToolOutput::new(output)),
    };
    pending
        .tx
        .send(result)
        .map_err(|_| anyhow::anyhow!("SDK tool call was cancelled"))
}

/// Execution adapter only, never installed in the shared registry. This keeps
/// hooks, telemetry and output limits identical to built-in tools.
pub(super) struct CallbackTool(pub String);
#[async_trait::async_trait]
impl Tool for CallbackTool {
    fn name(&self) -> &str {
        &self.0
    }
    fn description(&self) -> &str {
        "SDK callback"
    }
    fn parameters_schema(&self) -> Value {
        serde_json::json!({"type":"object"})
    }
    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        execute(&ctx.session_id, &self.0, input).await
    }
}

#[cfg(test)]
#[path = "sdk_tests.rs"]
mod tests;
