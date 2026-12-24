// Purpose: Expose the shared paced text buffer to the application.
// Invariants: Use the core buffer directly so all clients share its reveal behavior.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/stream_buffer.rs
// └── crates/jcode-tui-core/src/stream_buffer.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/stream_buffer.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/shared_names.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/mod.rs
pub(crate) use jcode_tui_core::stream_buffer::*;
