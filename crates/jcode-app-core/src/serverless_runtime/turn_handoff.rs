// Purpose: Yield a hosted turn between tools so an upgraded gateway can continue it.
// Invariants: Yield only a negotiated turn with a live worker, no background tasks and no queued input, after its session round-trips.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/turn_handoff.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_runtime/turn_handoff.rs
// └── crates/jcode-app-core/src/serverless_runtime.rs
use super::swarm;
use crate::agent::Agent;
use crate::session::Session;
use crate::tool::remote_exec;
use std::sync::Arc;

tokio::task_local! { pub(super) static TURN_HUB: (Arc<swarm::Hub>,Option<String>); }

/// Only an explicitly negotiated gateway turn may cross an upgrade boundary.
/// No host credentials, transports or active tool futures are serialized.
pub(crate) async fn yield_after_tools(agent: &Agent) -> bool {
    use jcode_serverless::gateway::handoff;
    if !handoff::requested() {
        return false;
    }
    let session = agent.session_for_history();
    let Ok(Some(origin)) =
        TURN_HUB.try_with(|(hub, origin)| origin.clone().filter(|_| hub.can_move(&session.id)))
    else {
        return false;
    };
    if remote_exec::selected_worker_usage(&session.id, Some(&origin))
        .await
        .1
        != Some(true)
        || crate::background::global()
            .has_live_session_tasks(&session.id)
            .await
        || !agent
            .soft_interrupt_queue()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    {
        return false;
    }
    // Use the same typed session format as local reload, including compaction,
    // message IDs, tool results and input turn identity. Round-trip before yielding.
    let Ok(raw) = serde_json::to_string(session) else {
        return false;
    };
    if raw.len() > 64 * 1024 * 1024 || serde_json::from_str::<Session>(&raw).is_err() {
        return false;
    }
    handoff::yield_state(serde_json::Value::String(raw))
}
