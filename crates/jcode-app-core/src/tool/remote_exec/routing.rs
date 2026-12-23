// Purpose: Decide whether a tool or session requires remote execution.
// Invariants: Reserve swarm child IDs even outside the binding lifetime and route only the workspace allowlist.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec/routing.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// └── crates/jcode-app-core/src/tool/remote_exec/dispatch.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/remote_exec/routing.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/tests.rs
// └── crates/jcode-app-core/src/tool/remote_exec_tests.rs
use super::*;

/// Whether this tool call should leave the runtime for `session_id`.
pub(crate) fn routes(tool: &str, session_id: &str) -> bool {
    ROUTED.contains(&tool) && has_remote_worker(session_id)
}

/// Whether `session_id` is backed by a remote execution worker (used to route
/// shell hooks and probe the remote environment).
pub fn has_remote_worker(session_id: &str) -> bool {
    // Reserve the namespace even before binding and after guard teardown.
    session_id.starts_with(SWARM_CHILD_PREFIX)
        || !matches!(session_worker_config(session_id), Target::Local)
}
