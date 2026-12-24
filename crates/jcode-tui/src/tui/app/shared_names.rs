// Purpose: Import the transcript, login, cost and cache names that app modules read through the app scope, and set the status notice lifetime.
// Invariants: Local and server cache hashes use the same message projection. Names stay private to crate::tui::app.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/shared_names.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/inert_provider.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// └── external: std [runtime]
pub(super) use super::auth::PendingLogin;
pub(super) use super::debug::DebugTrace;
pub(super) use super::inert_provider::InertRuntimeProvider;
pub(super) use super::session_usage::CostState;
pub(super) use super::tui_lifecycle_runtime::active_runtime_provider_key;
pub(super) use crate::tui::DisplayMessageRoleExt;
pub(super) use crate::tui::markdown::IncrementalMarkdownRenderer;
pub(super) use crate::tui::stream_buffer::StreamBuffer;
pub(super) use jcode_tui_messages::DisplayMessage;
use std::time::Duration;

// The cache-relevant projection lives in `jcode-message-types` (re-exported
// through `crate::message`) so this local path and the server event path in
// `jcode-app-core::agent::kv_cache_request_event` hash messages identically.
// If the two projections drift, remote sessions report false
// `harness:_prefix_changed` KV-cache misses.
pub(super) use crate::message::{cache_relevant_message_value, cache_relevant_messages};

/// How long a transient status notice stays on screen.
pub(super) const STATUS_NOTICE_TTL: Duration = Duration::from_secs(3);
