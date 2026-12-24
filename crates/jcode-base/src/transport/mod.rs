// Purpose: Expose shared local transport endpoints through the base transport module.
// Invariants: Keep listener and stream identities compatible with callers using jcode-transport directly.
// Outbound module/file tree:
// crates/jcode-base/src/transport/mod.rs
// └── crates/jcode-transport/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_api.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_assistant_tests.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_05_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_profile.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_task.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/provisional_session.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/sdk_callbacks.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery_replays.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/socket_turns.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/client_response_capability_tests.rs
// ├── crates/jcode-app-core/src/server/client_response_registry_tests.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/concurrency.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/attach_without_local_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/busy_existing_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/different_client_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/live_events_before_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/multiple_live_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/reconnect_takeover_with_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/same_client_takeover.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/catalog.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/account_pins.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/discovery.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_delta.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_snapshot.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/model_catalog.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/history_paging.rs
// ├── crates/jcode-app-core/src/server/history_timing.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade_tests.rs
// ├── crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/server/session_accounts_tests.rs
// ├── crates/jcode-app-core/src/server/session_metadata.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-app-core/src/server/socket_tests.rs
// ├── crates/jcode-app-core/src/server/startup_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/startup_tests.rs
// ├── crates/jcode-app-core/src/tool/communicate/transport.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests.rs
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
// ├── src/cli/acp/control_tests.rs
// ├── src/cli/acp/jcode_ext_tests.rs
// ├── src/cli/acp/jcode_ext_tests/steering.rs
// ├── src/cli/acp/tests/model_catalog.rs
// ├── src/cli/acp/tests/prompt_usage.rs
// └── src/cli/dispatch/tests/server_lifecycle.rs
//! Local IPC transport.
//!
//! Re-exported from `jcode-transport`, which owns the implementation so the
//! harness API bridge can use it without pulling in this crate. Kept as a
//! re-export because `crate::transport::...` is used throughout the codebase.

pub use jcode_transport::*;
