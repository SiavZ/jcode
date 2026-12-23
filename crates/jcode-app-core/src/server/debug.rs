// Purpose: Expose the debug client API and classify authorized transfer commands and passive subscriptions.
// Invariants: Disallow client-prefixed subscriptions and require the server namespace when general control is disabled.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug_client_forward.rs
// ├── crates/jcode-app-core/src/server/debug_help.rs
// ├── crates/jcode-app-core/src/server/debug_model_choice.rs
// ├── crates/jcode-app-core/src/server/debug_tests.rs
// └── crates/jcode-app-core/src/server/group_transfer.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_03_tests.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_tests.rs
// ├── crates/jcode-app-core/src/server/client_comm_context.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// ├── crates/jcode-app-core/src/server/client_comm_tests.rs
// ├── crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_grace_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_controls.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-app-core/src/server/client_reconnect_tests.rs
// ├── crates/jcode-app-core/src/server/client_response_capability.rs
// ├── crates/jcode-app-core/src/server/client_response_capability_tests.rs
// ├── crates/jcode-app-core/src/server/client_response_registry_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/client_attached_dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug_tests.rs
// ├── crates/jcode-app-core/src/server/debug_tests/transcript_routing_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server/lightweight_member.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-app-core/src/server/session_metadata.rs
// └── crates/jcode-app-core/src/server/window_closure_tests.rs
#![cfg_attr(
    test,
    allow(clippy::await_holding_lock, clippy::items_after_test_module)
)]

#[path = "debug_client_forward.rs"]
mod client_forward;
#[path = "debug_model_choice.rs"]
mod model_choice;

use super::debug_help::parse_namespaced_command;

mod connection;
pub(super) use connection::handle_debug_client;

fn debug_command_authorized(command: &str, general_debug_control: bool) -> bool {
    let (namespace, command) = parse_namespaced_command(command);
    general_debug_control
        || (namespace == "server" && super::group_transfer::is_production_command(command))
}

mod clients;
use clients::resolve_client_debug_sender;
#[cfg(test)]
use clients::resolve_transcript_target_session;
pub(super) use clients::{
    ClientConnectionInfo, ClientDebugState, forward_voice_activity, inject_transcript,
};

/// Passive, read-only event streams. Matches the commands accepted by
/// `maybe_handle_event_subscription_command`, which only the server namespace
/// reaches.
fn is_event_subscription_command(command: &str) -> bool {
    let (namespace, command) = parse_namespaced_command(command);
    namespace == "server"
        && (command == "events:subscribe" || command.starts_with("events:subscribe:"))
}

#[cfg(test)]
mod event_subscription_tests {
    use super::is_event_subscription_command;

    #[test]
    fn passive_event_streams_do_not_reserve_activity() {
        assert!(is_event_subscription_command("events:subscribe"));
        assert!(is_event_subscription_command(
            " events:subscribe:status_change,member_change"
        ));
        assert!(is_event_subscription_command("server:events:subscribe"));
        assert!(!is_event_subscription_command("client:events:subscribe"));
        assert!(!is_event_subscription_command("events:subscribed"));
        assert!(!is_event_subscription_command("events:recent"));
        assert!(!is_event_subscription_command("sessions"));
        assert!(!is_event_subscription_command("group_transfer:inspect:{}"));
    }
}

#[cfg(test)]
#[path = "debug_tests.rs"]
mod debug_tests;
