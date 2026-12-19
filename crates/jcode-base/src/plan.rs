// Purpose: Expose shared plan models, dependency graphs and diagram rendering under the base plan module.
// Invariants: Keep plan behavior and types owned by the shared plan crate.
// Outbound module/file tree:
// crates/jcode-base/src/plan.rs
// └── crates/jcode-plan/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/plan.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/workspace.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_write/proposals.rs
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
