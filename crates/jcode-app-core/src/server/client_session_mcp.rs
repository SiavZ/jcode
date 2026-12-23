// Purpose: Apply the selected session's MCP tool snapshot under its agent lock.
// Invariants: Defer busy registrations, inherit the client terminal environment and discard snapshots after an identity change.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session_mcp.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/subscribe_working_dir.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session_mcp.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/session_mcp.rs
// └── crates/jcode-app-core/src/server/subscription_mcp_rebind.rs
use super::*;

pub(in crate::server) async fn register(
    agent: &Arc<Mutex<Agent>>,
    registry: &Registry,
    events: &mpsc::UnboundedSender<ServerEvent>,
    pool: &Arc<crate::mcp::SharedMcpPool>,
    session_id: &str,
    working_dir: Option<PathBuf>,
) {
    let agent = Arc::clone(agent);
    let guard = Arc::clone(&agent).try_lock_owned();
    let busy = guard.is_err() || registry.mcp_registration_needs_background_update();
    let registry = registry.clone();
    let events = events.clone();
    let pool = Arc::clone(pool);
    let session_id = session_id.to_string();
    let update = crate::hooks::inherit_client_terminal_env(async move {
        let guard = match guard {
            Ok(guard) => guard,
            Err(_) => agent.lock_owned().await,
        };
        if guard.session_id() != session_id {
            crate::logging::debug(
                "Retired MCP subscription snapshot after session identity changed",
            );
            return;
        }
        let working_dir = match working_dir {
            Some(dir) => Some(PathBuf::from(super::effective_subscribe_working_dir(
                guard.working_dir(),
                &dir.to_string_lossy(),
                jcode_env::home_dir().as_deref(),
            ))),
            None => guard.working_dir().map(PathBuf::from),
        };
        registry
            .register_mcp_tools_for_dir(Some(events), Some(pool), Some(session_id), working_dir)
            .await;
    });
    if busy {
        crate::runtime_activity::spawn(update);
    } else {
        update.await;
    }
}
