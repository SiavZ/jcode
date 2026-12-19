// Purpose: Define the cloud command variants, pending handoff, child events and running job state used by the cloud commands.
// Invariants: A pending handoff keeps its originating session and request id so preparation results apply only to that request.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud/job.rs
// └── external: std [runtime]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui::app) enum CloudCommand {
    Move {
        host: Option<String>,
    },
    MoveSelected {
        host: Option<String>,
        include_sessions: Vec<String>,
        session_only: bool,
        dry_run: bool,
    },
    MoveUsage,
    Replace {
        host: Option<String>,
        yes: bool,
        dry_run: bool,
    },
    ReplaceUsage,
    Return,
    Where,
    Cancel,
    Prepare {
        host: Option<String>,
    },
    /// Restart the managed cloud daemon onto its selected runtime once idle.
    Reload {
        force: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct PendingCloudHandoff {
    pub(super) command: CloudCommand,
    pub(super) trimmed: String,
    pub(super) session_id: String,
    pub(super) request_id: u64,
    pub(super) prepared: bool,
    /// Checklist started by host preparation, continued by the transfer.
    pub(super) progress: Option<(usize, Vec<String>)>,
}

pub(in crate::tui::app) enum CloudEvent {
    Progress(String),
    Stderr(String),
    MobilePushResult(Result<String, String>),
    Done(Result<std::process::Output, String>),
}

pub(in crate::tui) struct CloudJob {
    pub(super) progress_message: usize,
    pub(super) steps: Vec<String>,
    pub(super) started: std::time::Instant,
    pub(super) frame: usize,
    pub(super) command: CloudCommand,
    pub(super) trimmed: String,
    pub(super) session_id: String,
    pub(super) rx: std::sync::mpsc::Receiver<CloudEvent>,
    pub(super) stderr: String,
    pub(super) preparation_for: Option<PendingCloudHandoff>,
}
