// Purpose: Expose context, channel and message handlers to both server request loops.
// Invariants: Keep the same server visibility for each handler and register delivery tests only in test builds.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_comm.rs
// ├── crates/jcode-app-core/src/server/client_comm_channels.rs
// ├── crates/jcode-app-core/src/server/client_comm_context.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// └── crates/jcode-app-core/src/server/client_comm_tests.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_comm.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_swarm.rs
// └── crates/jcode-app-core/src/server/client_lightweight_control.rs
pub(super) use super::client_comm_channels::{
    handle_comm_channel_members, handle_comm_list_channels, handle_comm_subscribe_channel,
    handle_comm_unsubscribe_channel,
};
pub(super) use super::client_comm_context::{
    handle_comm_list, handle_comm_read, handle_comm_share,
};
pub(super) use super::client_comm_message::handle_comm_message;

#[cfg(test)]
#[path = "client_comm_tests.rs"]
mod client_comm_tests;
