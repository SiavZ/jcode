// Purpose: Carry session environment, MCP servers, planning policy and approval callbacks to provider-owned tool runtimes.
// Invariants: Debug output omits environment names, values and server payloads. An unanswered approval stays distinct from a denial.
// Outbound module/file tree:
// crates/jcode-provider-core/src/session_launch.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/session_launch.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/provider.rs
// └── crates/jcode-provider-core/src/provider/runtime.rs
//! Session-scoped launch context for providers that start their own tools.

use std::collections::BTreeMap;

/// What a session's client supplied for the processes its tools run in.
/// Both maps may hold credentials, so `Debug` prints no env keys or values.
#[derive(Clone, Default, PartialEq)]
pub struct SessionLaunchContext {
    /// Prefix of this request retained as transcript, never newly submitted input.
    pub retained_messages: usize,
    /// Present only on an executing Claude Code request. Never exported to the CLI.
    pub admission: Option<InputAdmission>,
    /// Env overlay for tool subprocesses (`set_session_env`, ACP host env).
    pub env: BTreeMap<String, String>,
    /// Client MCP servers as Claude Code `mcpServers` entries keyed by name.
    pub mcp_servers: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone)]
pub struct InputAdmission {
    pub session: String,
    pub revision: Option<String>,
    pub selected: Vec<usize>,
    pub wakes: Vec<usize>,
    pub notice: bool,
    pub owner: std::sync::Arc<std::fs::File>,
}

impl PartialEq for InputAdmission {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.owner, &other.owner)
            && self.session == other.session
            && self.revision == other.revision
            && self.selected == other.selected
            && self.wakes == other.wakes
            && self.notice == other.notice
    }
}

impl std::fmt::Debug for SessionLaunchContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionLaunchContext")
            .field("env_vars", &self.env.len())
            .field("mcp_servers", &self.mcp_servers.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Asks the session's attached client to approve one provider-owned tool call
/// (`tool_call_id`, `tool_name`, `input`). Resolves to whether it was allowed,
/// or `None` when the client cannot answer and the session's own permission
/// policy must decide.
pub type ToolApprover = std::sync::Arc<
    dyn Fn(
            String,
            String,
            serde_json::Value,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<bool>> + Send>>
        + Send
        + Sync,
>;

type Later<T> = std::sync::Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>> + Send + Sync,
>;

/// A client may start to answer for a session while its turn runs.
#[derive(Clone)]
pub struct LaterApprover {
    /// Resolves once one is there. From then on no call may run unasked.
    pub arrives: Later<()>,
    /// The binding that then holds. The client may first be asked its access.
    pub binding: Later<ToolApprovalBinding>,
}

/// How a provider that runs its own tools must gate them for this session.
#[derive(Clone, Default)]
pub struct ToolApprovalBinding {
    /// Planning mode: only read-only tools may run.
    pub planning: bool,
    /// The attached client grants full access for this prompt.
    pub full_access: bool,
    /// Set when the attached client answers approval prompts.
    pub approver: Option<ToolApprover>,
    /// Set without an approver, when a client may still come.
    pub later: Option<LaterApprover>,
}
