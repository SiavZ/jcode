// Purpose: Measure cache, projection and inventory operations through completion or early return.
// Invariants: Start with an error outcome, record elapsed time on drop and exclude identifiers and error text from labels.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/cloud_preview/timing.rs
// └── crates/jcode-logging/src/sink.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/cloud_preview/timing.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
/// Static labels only: never attach hostnames, session IDs, paths or errors.
pub(in crate::tui::session_picker) struct StageTimer {
    stage: &'static str,
    outcome: &'static str,
    started: std::time::Instant,
}

impl StageTimer {
    pub(in crate::tui::session_picker) fn new(stage: &'static str) -> Self {
        Self {
            stage,
            outcome: "error",
            started: std::time::Instant::now(),
        }
    }

    pub(in crate::tui::session_picker) fn outcome(&mut self, outcome: &'static str) {
        self.outcome = outcome;
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static STAGE_TIMINGS: std::cell::RefCell<Vec<(&'static str, std::time::Duration)>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Drop for StageTimer {
    fn drop(&mut self) {
        #[cfg(test)]
        STAGE_TIMINGS.with_borrow_mut(|events| events.push((self.stage, self.started.elapsed())));
        crate::logging::info(&format!(
            "[CLOUD_TIMING] stage={} outcome={} duration_ms={}",
            self.stage,
            self.outcome,
            self.started.elapsed().as_millis()
        ));
    }
}

pub(super) fn stage_result<T, E>(
    operation: impl FnOnce() -> Result<T, E>,
    stage: &'static str,
) -> Option<T> {
    let mut timer = StageTimer::new(stage);
    match operation() {
        Ok(value) => {
            timer.outcome("success");
            Some(value)
        }
        Err(_) => None,
    }
}
