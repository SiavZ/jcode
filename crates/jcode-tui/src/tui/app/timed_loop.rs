// Purpose: Store a repeated task, deadline and queued prompt for its originating session.
// Invariants: Keep the queued prompt separate from the task so cancellation removes only loop work.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/timed_loop.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop/commands.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/timed_loop.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/session_commands_ui.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop/commands.rs
// └── crates/jcode-tui/src/tui/app/turn_fields.rs
use std::time::Instant;

pub(super) struct TimedLoop {
    session: String,
    deadline: Instant,
    task: String,
    queued: Option<String>,
}

mod commands;
