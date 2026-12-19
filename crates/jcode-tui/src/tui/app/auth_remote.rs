// Purpose: Own the remote login phase, private input, in-flight task and teardown state.
// Invariants: On drop, clean up unfinished idle OAuth flows and exclude imports and status probes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// └── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// └── crates/jcode-tui/src/tui/app/window_fields.rs
//! SSH-native login. Local credentials are accessed only after explicit import consent.
mod command;
mod login_keys;
mod onboarding;
mod picker;
mod poll;
mod private_input;
mod start;
#[cfg(test)]
mod tests;

use command::{Operation, Target, Task};

#[derive(Default)]
pub(super) struct Onboarding {
    checked: bool,
    task: Option<Task>,
}

impl Onboarding {
    fn dismiss(&mut self) {
        self.checked = true;
        self.task = None;
    }
}

const PROVIDERS: [&str; 6] = [
    "openai",
    "claude",
    "gemini",
    "antigravity",
    "google",
    "copilot",
];

#[derive(PartialEq, Eq)]
enum Phase {
    Choosing,
    ImportOffer,
    ImportConsent,
    Starting,
    Input,
    Completing,
    Cancelling,
    Finished,
}

// Intentionally not Debug/Clone: the input buffer can contain an OAuth secret.
pub(super) struct RemoteLogin {
    target: Target,
    provider: String,
    flow: String,
    phase: Phase,
    input_kind: String,
    input: String,
    task: Option<Task>,
    operation: Option<Operation>,
    quit_after_cancel: bool,
}

impl RemoteLogin {
    fn run(&mut self, operation: Operation, payload: Option<String>) {
        self.operation = Some(operation);
        self.task = Some(Task::spawn(
            self.target.clone(),
            self.provider.clone(),
            self.flow.clone(),
            operation,
            payload,
        ));
    }
}

impl Drop for RemoteLogin {
    fn drop(&mut self) {
        // A waiting-for-paste flow has no Task to cancel. Graceful teardown still
        // invalidates its pending remote authorization, without touching credentials.
        if self.task.is_none()
            && !self.provider.is_empty()
            && self.phase != Phase::Finished
            && !matches!(self.operation, Some(Operation::Import | Operation::Status))
        {
            command::cleanup_detached(
                self.target.clone(),
                self.provider.clone(),
                self.flow.clone(),
            );
        }
    }
}
