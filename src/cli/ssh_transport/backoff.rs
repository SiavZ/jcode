// Purpose: Compute the reconnect delay and decide which failures are logged.
// Invariants: The delay grows to a fixed maximum and resets after a success.
// Outbound module/file tree:
// src/cli/ssh_transport/backoff.rs
// ├── external: std [runtime]
// └── src/cli/ssh_transport.rs
use std::sync::Mutex;
use std::time::Duration;

use super::RECONNECT_BACKOFF_MAX;

/// Backoff for failed SSH reconnects. Without it a client that retries
/// promptly (e.g. during a DNS outage) spawns SSH several times a second and
/// floods the log with identical errors.
#[derive(Default)]
pub(super) struct ReconnectBackoff {
    pub(super) failures: u32,
    retry_after: Option<std::time::Instant>,
}

impl ReconnectBackoff {
    pub(super) fn delay(failures: u32) -> Duration {
        let secs = 1u64 << failures.saturating_sub(1).min(5);
        Duration::from_secs(secs).min(RECONNECT_BACKOFF_MAX)
    }
    pub(super) fn blocked(&self, now: std::time::Instant) -> bool {
        self.retry_after.is_some_and(|at| now < at)
    }
    pub(super) fn should_defer(&self, now: std::time::Instant, user_requested_retry: bool) -> bool {
        !user_requested_retry && self.blocked(now)
    }
    /// Record a failure. Returns true when it should be logged (first failure,
    /// then every power of two) so long outages produce a handful of lines.
    pub(super) fn fail(&mut self, now: std::time::Instant) -> bool {
        self.failures = self.failures.saturating_add(1);
        self.retry_after = Some(now + Self::delay(self.failures));
        self.failures.is_power_of_two()
    }
    pub(super) fn succeed(&mut self) -> Option<u32> {
        let previous = std::mem::take(&mut self.failures);
        self.retry_after = None;
        (previous > 0).then_some(previous)
    }
}

pub(super) fn record_reconnect_failure(backoff: &Mutex<ReconnectBackoff>) -> (bool, u32) {
    match backoff.lock() {
        Ok(mut b) => {
            let log = b.fail(std::time::Instant::now());
            (log, b.failures)
        }
        Err(_) => (true, 0),
    }
}
