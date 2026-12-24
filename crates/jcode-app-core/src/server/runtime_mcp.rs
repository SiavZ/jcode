// Purpose: Run accepted MCP controls outside the socket loop for the receiving session.
// Invariants: Hold the concurrency permit and activity reservation, use the session registry and verify attachment before replying.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_mcp.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/runtime_commands.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_mcp.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
//! Run accepted MCP controls outside the socket loop with receiving-session ownership.
use super::*;
use crate::tool::Registry;

#[expect(
    clippy::too_many_arguments,
    reason = "captures the connection and session state before the socket can detach or switch"
)]
pub(super) fn spawn_control(
    id: u64,
    args: Vec<String>,
    session_id: &str,
    connection_id: &str,
    agent: &Arc<Mutex<Agent>>,
    registry: &Registry,
    sessions: &SessionAgents,
    connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    terminal_env: Vec<(String, String)>,
    slots: &Arc<tokio::sync::Semaphore>,
    activity: Option<crate::runtime_activity::ActivityReservation>,
) {
    let Ok(permit) = Arc::clone(slots).try_acquire_owned() else {
        if tx
            .send(ServerEvent::Error {
                id,
                message: "Too many MCP controls are in progress. Wait for one to finish.".into(),
                retry_after_secs: None,
                server_resumes: false,
            })
            .is_err()
        {
            crate::logging::debug("MCP control rejection receiver disconnected");
        }
        return;
    };
    let registry = match sessions.tool_registry(session_id) {
        Some(registry) => registry,
        None => registry.clone(),
    };
    let session_id = session_id.to_string();
    let connection_id = connection_id.to_string();
    let connections = Arc::clone(connections);
    let members = Arc::clone(members);
    let tx = tx.clone();
    let working_dir = match agent.try_lock() {
        Ok(owner) => owner.working_dir().map(std::path::PathBuf::from),
        Err(_) => None,
    };
    // Dropping the connection must not cancel an accepted configuration write.
    tokio::spawn(crate::hooks::with_client_terminal_env(
        terminal_env,
        async move {
            let (_activity, _permit) = (activity, permit);
            let working_dir = working_dir.or_else(|| {
                match crate::server::run_blocking_io(|| {
                    crate::session::Session::load_startup_stub(&session_id)
                }) {
                    Ok(saved) => saved.working_dir.map(std::path::PathBuf::from),
                    Err(error) => {
                        crate::logging::debug(&format!(
                            "MCP control directory unavailable for {session_id}: {error}"
                        ));
                        None
                    }
                }
            });
            let result =
                super::runtime_commands::mcp(&registry, &session_id, working_dir.as_deref(), &args)
                    .await;
            if !args.is_empty() {
                super::fanout_session_event(&members, &session_id, registry.mcp_status().await)
                    .await;
            }
            let event = match result {
                Ok((mut data, message)) => {
                    data["session_id"] = serde_json::json!(session_id);
                    ServerEvent::RuntimeCommandResult {
                        id,
                        command: "mcp".into(),
                        data,
                        message,
                    }
                }
                Err(error) => ServerEvent::Error {
                    id,
                    message: error.to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            };
            let connections = connections.read().await;
            if connections
                .get(&connection_id)
                .is_some_and(|info| info.session_id == session_id)
                && let Err(error) = tx.send(event)
            {
                crate::logging::debug(&format!("MCP control receiver closed: {error}"));
            }
        },
    ));
}
