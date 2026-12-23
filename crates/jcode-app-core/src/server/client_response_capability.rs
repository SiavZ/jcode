// Purpose: Refresh user-response and ask-user registrations from the current connection set.
// Invariants: Recheck connections after acquiring a busy agent and clear the closing attachment before recomputing capabilities.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_response_capability.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_response_capability.rs
// ├── crates/jcode-app-core/src/server/client_response_capability_tests.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/readiness.rs
// └── crates/jcode-app-core/src/server/headless_live_turn_tests.rs
use super::{Agent, ClientConnectionInfo, SessionAgents};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};

type Connections = Arc<RwLock<HashMap<String, ClientConnectionInfo>>>;

/// Re-read attachment capabilities only after acquiring the Agent. A queued
/// update must never replay a snapshot taken before a migration or disconnect.
pub(in crate::server) async fn refresh_session(
    sessions: &SessionAgents,
    connections: &Connections,
    session_id: &str,
) {
    // Questions route without the Agent lock, so a TUI that reattaches while
    // a turn holds the Agent is reachable from that same turn.
    {
        let connections = connections.read().await;
        let capable = connections
            .iter()
            .filter(|(_, info)| info.session_id == session_id)
            .filter_map(|(id, info)| Some((id.clone(), info.ask_user_tx.clone()?)))
            .collect();
        crate::tool::ask_user_route::sync(session_id, capable);
        if let Some(info) = connections
            .values()
            .filter(|info| info.session_id == session_id && !info.terminal_env.is_empty())
            .max_by_key(|info| info.last_seen)
        {
            crate::session_env::set_session_client_terminal_env(
                session_id,
                info.terminal_env.clone(),
            );
        }
    }
    let Some(agent) = sessions.read().await.get(session_id).cloned() else {
        return;
    };
    if try_apply(&agent, connections, session_id).await {
        return;
    }
    let connections = Arc::clone(connections);
    let session_id = session_id.to_owned();
    tokio::spawn(async move {
        loop {
            // Wait for the Agent without holding the connection registry, then
            // take the registry only if it is free: attachment cleanup locks
            // registry -> Agent, so never wait for the registry while holding
            // the Agent. Apply under this guard: releasing it first hands the
            // fair mutex to the next queued retry, and two retries for one
            // session would then pass it back and forth forever.
            let mut guard = agent.lock().await;
            if let Ok(connections) = connections.try_read() {
                apply(&mut guard, &connections, &session_id).await;
                break;
            }
            drop(guard);
            drop(connections.read().await);
        }
    });
}

async fn try_apply(agent: &Arc<Mutex<Agent>>, connections: &Connections, session_id: &str) -> bool {
    let connections = connections.read().await;
    let Ok(mut agent) = agent.try_lock() else {
        return false;
    };
    apply(&mut agent, &connections, session_id).await;
    true
}

async fn apply(
    agent: &mut Agent,
    connections: &HashMap<String, ClientConnectionInfo>,
    session_id: &str,
) {
    let attached = || {
        connections
            .values()
            .filter(|info| info.session_id == session_id)
    };
    let enabled = attached().any(|info| info.supports_user_response);
    agent.set_desktop_response_capability(enabled).await;
    let ask_user = attached().any(|info| info.ask_user_tx.is_some());
    agent.set_ask_user_enabled(ask_user).await;
}

/// EOF means this transport cannot answer, even while its session is retained
/// for reconnect or a background turn. Do not wait for the cleanup grace timer.
pub(in crate::server) async fn disconnect(
    sessions: &SessionAgents,
    connections: &Connections,
    connection_id: &str,
    session_id: &str,
) {
    if let Some(info) = connections.write().await.get_mut(connection_id) {
        info.supports_user_response = false;
        info.ask_user_tx = None;
    }
    refresh_session(sessions, connections, session_id).await;
}
