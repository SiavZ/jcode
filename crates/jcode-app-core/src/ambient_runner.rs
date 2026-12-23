// Purpose: Expose the shared ambient runner handle through the established application import path.
// Invariants: The export creates no additional loop, queue or runner state.
// Outbound module/file tree:
// crates/jcode-app-core/src/ambient_runner.rs
// └── crates/jcode-app-core/src/ambient/runner.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/ambient_runner.rs
// ├── crates/jcode-app-core/src/channel.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug_ambient.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// └── crates/jcode-app-core/src/tool/ambient.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

pub use crate::ambient::runner::AmbientRunnerHandle;
