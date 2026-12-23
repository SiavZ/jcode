// Purpose: Return asynchronous usage command results to the connection that requested them.
// Invariants: Hold the activity reservation through the lookup and suppress delivery after the connection changes sessions.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_usage/runtime_reply.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/runtime_commands.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

/// Capture the reply and reload reservation before the reader can switch sessions.
pub(in crate::server) fn request_runtime_usage(
    id: u64,
    args: Vec<String>,
    tx: mpsc::UnboundedSender<ServerEvent>,
    activity: Option<crate::runtime_activity::ActivityReservation>,
    connection_id: String,
    session_id: String,
    connections: std::sync::Arc<
        tokio::sync::RwLock<std::collections::HashMap<String, super::super::ClientConnectionInfo>>,
    >,
) {
    tokio::spawn(async move {
        let _activity = activity;
        let event = match super::super::runtime_commands::usage(&args).await {
            Ok((data, message)) => ServerEvent::RuntimeCommandResult {
                id,
                command: "usage".into(),
                data,
                message,
            },
            Err(error) => ServerEvent::Error {
                id,
                message: crate::util::format_error_chain(&error),
                retry_after_secs: None,
                server_resumes: false,
            },
        };
        let connections = connections.read().await;
        if connections
            .get(&connection_id)
            .is_some_and(|info| info.session_id == session_id)
            && tx.send(event).is_err()
        {
            crate::logging::debug("Runtime usage observer disconnected");
        }
    });
}
