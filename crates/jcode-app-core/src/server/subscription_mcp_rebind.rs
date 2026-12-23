// Purpose: Pass the reported subscribe directory to the live session MCP registrar.
// Invariants: Preserve the session identity, event sender, tool registry and shared pool across the asynchronous update.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/subscription_mcp_rebind.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_session_mcp.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/subscription_mcp_rebind.rs
// └── crates/jcode-app-core/src/server/subscribe_working_dir.rs
/// Reconcile the current client snapshot on the authoritative live registry.
pub(in crate::server) async fn rebind_mcp_dir(
    registry: &crate::tool::Registry,
    agent: &std::sync::Arc<tokio::sync::Mutex<crate::agent::Agent>>,
    reported: Option<&str>,
    event_tx: &tokio::sync::mpsc::UnboundedSender<crate::protocol::ServerEvent>,
    pool: &std::sync::Arc<crate::mcp::SharedMcpPool>,
    session_id: &str,
) {
    crate::server::client_session::session_mcp::register(
        agent,
        registry,
        event_tx,
        pool,
        session_id,
        reported.map(std::path::PathBuf::from),
    )
    .await;
}
