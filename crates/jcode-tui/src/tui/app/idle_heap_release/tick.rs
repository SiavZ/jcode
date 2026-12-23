// Purpose: Run the retained memory watchdog and debounced idle trim from the client tick.
// Invariants: Run the watchdog even during activity and rearm idle trimming after work resumes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/idle_heap_release/tick.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_heap_release.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/idle_heap_release/tick.rs
// └── crates/jcode-tui/src/tui/app/idle_heap_release.rs
use super::*;

impl App {
    /// Called from the periodic tick loops (local and remote). Trims retained
    /// heap once per idle period, going quiet until the next busy->idle edge.
    pub(in crate::tui::app) fn maybe_release_idle_heap(&mut self) {
        let idle = !crate::tui::TuiState::is_processing(self)
            && self.streaming.streaming_text.is_empty()
            && crate::tui::TuiState::time_since_activity(self)
                .is_none_or(|since| since >= IDLE_TRIM_AFTER);

        let now = std::time::Instant::now();
        if retention_check_due(self.idle_heap_release.last_retention_check, now) {
            self.idle_heap_release.last_retention_check = Some(now);
            let threshold = client_retention_trim_threshold_bytes(
                crate::process_memory::retention_trim_threshold_bytes(),
            );
            if threshold != u64::MAX
                && crate::process_memory::release_retained_heap_if_excessive(
                    "client_retention_watchdog",
                    threshold,
                    RETENTION_CHECK_INTERVAL,
                )
            {
                if idle {
                    self.idle_heap_release.trimmed_this_idle_period = true;
                    self.idle_heap_release.last_idle_trim = Some(now);
                }
                return;
            }
        }

        if !idle {
            self.idle_heap_release.trimmed_this_idle_period = false;
            self.idle_heap_release.last_idle_trim = None;
            return;
        }

        // Below-threshold retention still regrows steadily on idle clients
        // (heartbeats, remote snapshots), so re-trim on a slow cadence even
        // after the once-per-idle trim already ran.
        let periodic_retrim_due = idle_retrim_due(self.idle_heap_release.last_idle_trim, now);
        if self.idle_heap_release.trimmed_this_idle_period && !periodic_retrim_due {
            return;
        }

        // Shared debounce with the turn-completion hook, so a turn that just
        // trimmed does not get an immediate duplicate idle trim.
        if crate::process_memory::release_retained_heap_debounced(
            "client_idle",
            std::time::Duration::from_secs(60),
        ) {
            self.idle_heap_release.trimmed_this_idle_period = true;
            self.idle_heap_release.last_idle_trim = Some(now);
        }
    }
}
