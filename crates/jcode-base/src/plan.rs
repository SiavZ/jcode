// Purpose: Expose shared plan models, dependency graphs and diagram rendering under the base plan module.
// Invariants: Keep plan behavior and types owned by the shared plan crate.
// Outbound module/file tree:
// crates/jcode-base/src/plan.rs
// └── crates/jcode-plan/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/plan.rs
// ├── crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-app-core/src/replay/tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/clear.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/attach_without_local_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/busy_existing_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/different_client_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/live_events_before_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/multiple_live_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/reconnect_takeover_with_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/same_client_takeover.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_session_admin.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/queries.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/workspace.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_write.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_write/proposals.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/recovered_assignment.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/input.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/model.rs
// ├── crates/jcode-base/src/session_tests/export_redaction.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/tests/clear_runtime_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_events.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_no_inline_graph.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_reset_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// └── crates/jcode-tui/src/tui/swarm_plan_graph.rs
pub use jcode_plan::*;
