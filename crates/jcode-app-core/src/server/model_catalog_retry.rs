// Purpose: Coalesce catalog updates while an active turn owns the agent lock.
// Invariants: Keep the earliest queued deadline, cap exponential delays at 1600 ms and reset on completion.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/model_catalog_retry.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/model_catalog_retry.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_catalog_retry_tests.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_events.rs
use super::*;

/// A single coalesced refresh, with bounded polling while a turn holds the agent.
/// Keep retrying until idle rather than losing the last catalog update of a turn.
#[derive(Default)]
pub(super) struct ModelCatalogRetry {
    pub(super) deadline: Option<tokio::time::Instant>,
    pub(super) attempts: u32,
}

impl ModelCatalogRetry {
    pub(super) fn queue(&mut self) {
        self.deadline.get_or_insert_with(tokio::time::Instant::now);
    }

    pub(super) fn busy(&mut self) {
        let millis = 100u64 << self.attempts.min(4);
        self.attempts = self.attempts.saturating_add(1);
        self.deadline = Some(tokio::time::Instant::now() + Duration::from_millis(millis));
    }

    pub(super) fn complete(&mut self) {
        *self = Self::default();
    }
}
