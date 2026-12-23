// Purpose: Look up registered tools and transfer running calls to the worker background manager on handoff.
// Invariants: Leave policy and hooks to the runtime, retain bash handoff ownership and detach work only when adopted.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec/worker/local.rs
// ├── crates/jcode-app-core/src/running_tool_registry.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio_util [runtime]
use super::*;

/// Run a routed call so Alt+B/Ctrl+B can hand it off to the background.
///
/// For hosted (serverless) sessions the agent loop lives in the gateway, so
/// the local agent never registers the call it is "awaiting". Without this,
/// the server answered every background request with "No running tool to
/// move to background" while e.g. a long `bg wait` blocked the turn.
pub(super) async fn execute_backgroundable(
    registry: &Registry,
    name: String,
    input: serde_json::Value,
    ctx: ToolContext,
) -> Result<ToolOutput> {
    let session_id = ctx.session_id.clone();
    let Some(signal) = crate::server::background_tool_signal_for_session(&session_id) else {
        return registry.execute_local(&name, input, ctx).await;
    };
    let display_name = input
        .get("intent")
        .and_then(|v| v.as_str())
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .map(|s| crate::util::truncate_str(&s, 28).to_string());
    let call_id = ctx.tool_call_id.clone();
    let registry = registry.clone();
    let tool_name = name.clone();
    let notify = input.get("notify").and_then(Value::as_bool).unwrap_or(true);
    let wake = input.get("wake").and_then(Value::as_bool).unwrap_or(notify);
    let owner = Arc::new(crate::background::ToolHandoff::default());
    let requested = owner.request_signal();
    let call = async move { registry.execute_local(&tool_name, input, ctx).await };
    let work = if name == "bash" {
        tokio::spawn(owner.scope(call))
    } else {
        tokio::spawn(call)
    };
    let mut work = tokio_util::task::AbortOnDropHandle::new(work);
    signal.reset();
    let running = crate::running_tool_registry::register(&session_id, &call_id, &name);
    let manual = tokio::select! {
        biased;
        res = &mut work => return res.context("Tool task panicked")?,
        _ = signal.notified() => true,
        _ = requested.notified() => false,
    };
    drop(running);
    signal.reset();
    let (notify, wake, reason) = if manual {
        (true, false, "by user request")
    } else {
        (notify || wake, wake, "after its foreground timeout")
    };
    let info = crate::background::global()
        .adopt_handoff(
            Some(owner),
            &name,
            display_name,
            &session_id,
            notify,
            wake,
            work.detach(),
        )
        .await;
    Ok(ToolOutput::new(format!(
        "Tool '{name}' was moved to background {reason} (task_id: {}).\n\n{}",
        info.task_id,
        crate::tool::BACKGROUND_WAIT_GUIDANCE
    ))
    .with_metadata(serde_json::json!({"background": true, "task_id": info.task_id})))
}

impl Registry {
    /// Execute a tool in this process with no hooks, policy, telemetry or
    /// context guard. The runtime applies all of those around the remote call.
    pub(super) async fn execute_local(
        &self,
        name: &str,
        input: Value,
        ctx: ToolContext,
    ) -> Result<ToolOutput> {
        let tool: Arc<dyn Tool> = self
            .tools
            .read()
            .await
            .get(name)
            .cloned()
            .with_context(|| format!("unknown tool `{name}`"))?;
        tool.execute(input, ctx).await
    }
}
