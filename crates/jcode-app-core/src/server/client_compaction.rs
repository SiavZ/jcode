// Purpose: Request manual compaction through the daemon's metadata authority and publish its result.
// Invariants: Bind the caller and request scope to the same attachment and grant only the compaction capability.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_compaction.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/session_metadata.rs
// ├── crates/jcode-app-core/src/session_commands/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_compaction.rs
// └── crates/jcode-app-core/src/server/client_actions.rs
use super::{Agent, Arc, Mutex, ServerEvent, mpsc};

static COMPACT_CAPABILITIES: std::sync::LazyLock<[String; 1]> =
    std::sync::LazyLock::new(|| [crate::session_commands::COMPACT_CAPABILITY.to_owned()]);

/// The daemon authority owns every session it serves (as for metadata); the
/// private transport lets an attached caller compact its own session.
pub(in crate::server) fn daemon_compact_context(
    caller: &str,
) -> crate::session_commands::MetadataAuthorityContext<'_> {
    crate::session_commands::MetadataAuthorityContext {
        owning_authority: &crate::server::client_lifecycle::session_metadata::AUTHORITY,
        caller_identity: caller,
        capabilities: &*COMPACT_CAPABILITIES,
        request_scope: caller,
    }
}

pub(in crate::server) fn handle_compact(
    id: u64,
    focus: Option<String>,
    connection_id: &str,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let agent = Arc::clone(agent);
    let tx = client_event_tx.clone();
    let caller = connection_id.to_owned();
    crate::runtime_activity::spawn(async move {
        let mut agent_guard = agent.lock().await;
        let session_id = agent_guard.session_id().to_string();
        let (message, success) =
            agent_guard.request_manual_compaction(focus, &daemon_compact_context(&caller));
        drop(agent_guard);

        if success {
            crate::runtime_memory_log::emit_event(
                crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                    "manual_compaction_requested",
                    "manual_compaction_started",
                )
                .with_session_id(session_id)
                .force_attribution(),
            );
        }

        let result = ServerEvent::CompactResult {
            id,
            message,
            success,
        };
        if tx.send(result).is_err() {
            crate::logging::debug("Client disconnected before compaction result delivery");
        }
    });
}
