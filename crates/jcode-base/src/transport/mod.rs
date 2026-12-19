// Purpose: Expose shared local transport endpoints through the base transport module.
// Invariants: Keep listener and stream identities compatible with callers using jcode-transport directly.
// Outbound module/file tree:
// crates/jcode-base/src/transport/mod.rs
// └── crates/jcode-transport/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/session_metadata.rs
// ├── crates/jcode-app-core/src/tool/debug_socket.rs
// ├── crates/jcode-base/src/gateway/lifecycle_tests.rs
// ├── crates/jcode-base/src/gateway/relay.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/registry_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_feedback_roles.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/backend/startup_accounts_tests.rs
// ├── crates/jcode-tui/src/tui/backend/startup_connection.rs
// ├── crates/jcode-voice/src/dictation.rs
// ├── src/cli/acp/control_dispatch_tests.rs
// ├── src/cli/acp/control_edge_tests.rs
// └── src/cli/acp/control_tests.rs
//! Local IPC transport.
//!
//! Re-exported from `jcode-transport`, which owns the implementation so the
//! harness API bridge can use it without pulling in this crate. Kept as a
//! re-export because `crate::transport::...` is used throughout the codebase.

pub use jcode_transport::*;
