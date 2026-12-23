// Purpose: Expose handoff types and command handlers and configure replacement arguments.
// Invariants: Set the selected working directory and pass host and confirmation flags individually.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/execution.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/failure.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/job.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/progress.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_completion.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_failure_details.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/execution.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/destinations.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/prepared_handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/progress.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/queue.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// └── crates/jcode-tui/src/tui/app/turn_fields.rs
//! `/cloud` moves a session and its swarm. `/local` returns ungrouped sessions.
//!
//! The heavy lifting is the `jcode cloud move|return` CLI. The TUI only runs it
//! for the current session between turns, surfaces the result in the chat, and
//! then reattaches at the new location (SSH attach for `/cloud`, local resume
//! for `/local`). An uncertain group activation keeps source sessions fenced
//! until the same move is retried, rather than risking two active owners.
//!
//! Mid-turn requests replace one pending destination. Only host preparation may
//! run during a turn: it does not snapshot the session or migrate a process.
//! Move/return waits for idle and no staged turn. Status preserves the pending
//! request. Cancellation drops it but does not kill an already-running child.
//! Preparation results belong to the exact request, never its replacement.
//! Unsent composer/queue state refuses acceptance and cancels a pending request
//! at dispatch. A changed active session also cancels it. Canceled host-only
//! preparation does not prevent continued work in the original session.

#[path = "commands_cloud_failure_details.rs"]
mod failure_details;
use failure_details::{cloud_failure_details, cloud_failure_reason};

use super::{App, CloudHandoff, DisplayMessage};
#[path = "commands_cloud_completion.rs"]
mod completion;
use completion::finish_cloud_command;
mod request;
pub(super) use request::*;
mod handoff;
mod progress;
use progress::*;
mod failure;
pub(super) use failure::*;
mod job;
pub(super) use job::{CloudCommand, CloudEvent};
pub(in crate::tui) use job::{CloudJob, PendingCloudHandoff};

mod execution;
use execution::start_cloud_command;

fn configure_replacement(
    cmd: &mut std::process::Command,
    host: Option<&str>,
    yes: bool,
    dry_run: bool,
    cwd: &std::path::Path,
) {
    cmd.args(["replace", "--json"]).current_dir(cwd);
    if yes {
        cmd.arg("--yes");
    }
    if dry_run {
        cmd.arg("--dry-run");
    }
    if let Some(host) = host {
        cmd.args(["--host", host]);
    }
}

#[cfg(test)]
#[path = "commands_cloud_tests.rs"]
mod tests;
