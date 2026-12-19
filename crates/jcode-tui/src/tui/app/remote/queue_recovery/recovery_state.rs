// Purpose: Define the soft interrupt recovery marker that App stores as a field.
// Invariants: Each marker keeps the time recovery started; only the ById form carries a request id.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/queue_recovery/recovery_state.rs
// └── external: std [runtime]
use std::time::Instant;

#[derive(Clone, Copy)]
pub(in crate::tui::app) enum SoftInterruptRecovery {
    ById(u64, Instant),
    ClearAll(u64, Instant, usize),
    RetryClear(Instant),
}

impl SoftInterruptRecovery {
    pub(in crate::tui::app) fn request_id(self) -> Option<u64> {
        match self {
            Self::ById(id, _) | Self::ClearAll(id, _, _) => Some(id),
            Self::RetryClear(_) => None,
        }
    }

    pub(super) fn started(self) -> Instant {
        match self {
            Self::ById(_, started) | Self::ClearAll(_, started, _) | Self::RetryClear(started) => {
                started
            }
        }
    }
}
