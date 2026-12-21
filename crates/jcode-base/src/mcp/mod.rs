// Purpose: Expose the MCP client, configuration, trust, shared pool, cache and tool interfaces.
// Invariants: Keep transport implementation modules private and preserve public paths for protocol types, timeouts and consent operations.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/budget.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/discovery.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/plugin_source.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/mcp/schema_cache.rs
// ├── crates/jcode-base/src/mcp/tool.rs
// └── crates/jcode-base/src/mcp/trust.rs
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-app-core/src/agent_tests/deferred_tools/announcements.rs
// ├── crates/jcode-app-core/src/agent_tests/mcp_remote_cache/refresh.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/tests/mcp_stdio_collision_integration.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/turn_fields.rs
//! MCP (Model Context Protocol) client implementation
//!
//! Connects to MCP servers via JSON-RPC over stdio, Streamable HTTP, or legacy
//! HTTP+SSE. Remote servers support static headers and explicit OAuth login.
//! Supports shared server pools so multiple sessions reuse the same
//! MCP server processes instead of spawning duplicates.

pub mod budget;
mod client;
mod discovery;
mod manager;
pub mod oauth;
mod plugin_source;
pub mod pool;
mod project_approval;
pub use project_approval::revoke_project_mcp;
mod protocol;
mod trust;
pub use trust::{
    ProjectMcpReview, ProjectMcpServerReview, mcp_scope_review, project_mcp_is_trusted,
    project_mcp_review, trust_project_mcp,
};
mod remote;
pub mod schema_cache;
mod tool;

pub use client::{
    DEFAULT_MCP_REQUEST_TIMEOUT, McpClient, McpHandle, interactive_connect, request_timeout_for,
};
pub use manager::{McpManager, SESSION_MCP_SOURCE};
pub use pool::{SharedMcpPool, get_shared_pool, init_shared_pool};
pub use protocol::*;
pub use schema_cache::{McpSchemaCache, fingerprint_config};
pub use tool::{
    McpTool, create_mcp_tools, create_mcp_tools_from_cached, create_mcp_tools_from_cached_many,
    dispatch_name, dispatch_names, render_content, take_accept_large_output,
};
