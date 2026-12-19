// Purpose: Schedule device-token and activation polling delays.
// Invariants: Never poll faster than one second, cap slow-down delays at 60 seconds and error backoff at 30 seconds.
// Outbound module/file tree:
// crates/jcode-base/src/subscription_api/polling.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/subscription_api/polling.rs
// └── crates/jcode-base/src/subscription_api.rs
use std::time::Duration;

/// Deterministic retry policy shared by device-token and activation polling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollingBackoff {
    base: Duration,
    delay: Duration,
}

impl PollingBackoff {
    pub fn new(base: Duration) -> Self {
        let base = base.max(Duration::from_secs(1));
        Self { base, delay: base }
    }

    pub fn delay(&self) -> Duration {
        self.delay
    }

    pub fn on_pending(&mut self) {
        self.delay = self.base;
    }

    pub fn on_slow_down(&mut self, retry_after: Option<Duration>) {
        self.delay = retry_after
            .unwrap_or(self.delay + Duration::from_secs(5))
            .max(self.base)
            .min(Duration::from_secs(60));
    }

    pub fn on_offline_error(&mut self) {
        self.delay = (self.delay * 2).min(Duration::from_secs(30));
    }

    pub fn on_server_error(&mut self) {
        self.on_offline_error();
    }

    pub fn on_successful_poll(&mut self) {
        self.delay = self.base;
    }
}
