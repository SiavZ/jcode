// Purpose: Track streaming tokens-per-second timing windows and start the inline usage card and background provider usage report.
// Invariants: A usage report already refreshing is not requested again, and tokens per second needs over 0.1 s of observed time and nonzero output.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context_usage_cards.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

impl App {
    pub(in crate::tui::app) fn current_streaming_tps_elapsed(&self) -> Duration {
        let mut elapsed = self.streaming.streaming_tps_elapsed;
        if let Some(start) = self.streaming.streaming_tps_start {
            elapsed += start.elapsed();
        }
        elapsed
    }

    pub(in crate::tui::app) fn snapshot_streaming_tps(&mut self) {
        self.streaming.streaming_tps_observed_output_tokens =
            self.streaming.streaming_total_output_tokens;
        self.streaming.streaming_tps_observed_elapsed = self.current_streaming_tps_elapsed();
    }

    pub(in crate::tui::app) fn resume_streaming_tps(&mut self) {
        self.cost.remote_call.tps_timed = true;
        self.streaming.streaming_tps_collect_output = true;
        if self.streaming.streaming_tps_start.is_none() {
            self.streaming.streaming_tps_start = Some(Instant::now());
        }
    }

    pub(in crate::tui::app) fn pause_streaming_tps(&mut self, keep_collecting_output: bool) {
        if let Some(start) = self.streaming.streaming_tps_start.take() {
            self.streaming.streaming_tps_elapsed += start.elapsed();
        }
        self.streaming.streaming_tps_collect_output = keep_collecting_output;
    }

    pub(in crate::tui::app) fn reset_streaming_tps(&mut self) {
        self.cost.remote_call.tps_base = None;
        self.cost.remote_call.tps_timed = false;
        self.cost.remote_call.tps_overflow = false;
        self.streaming.response_output.reset();
        self.streaming.streaming_tps_start = None;
        self.streaming.streaming_tps_elapsed = Duration::ZERO;
        self.streaming.streaming_tps_collect_output = false;
        self.streaming.streaming_tps_incomplete = false;
        self.streaming.streaming_total_output_tokens = 0;
        self.streaming.streaming_tps_observed_output_tokens = 0;
        self.streaming.streaming_tps_observed_elapsed = Duration::ZERO;
    }

    pub(in crate::tui::app) fn open_usage_inline_loading(&mut self) {
        self.usage_reset.display_source_key = None;
        self.push_usage_loading_card();
        self.inline_interactive_state = None;
        self.inline_view_state = None;
        self.input.clear();
        self.cursor_pos = 0;
        self.set_status_notice("Usage → refreshing");
    }

    pub(in crate::tui::app) fn request_usage_report(&mut self) {
        use crate::bus::{Bus, BusEvent};

        if self.usage_report_refreshing {
            return;
        }
        self.usage_report_refreshing = true;

        let publish = || async move {
            let results = crate::usage::fetch_all_provider_usage_progressive(|progress| {
                Bus::global().publish(BusEvent::UsageReportProgress(progress));
            })
            .await;
            Bus::global().publish(BusEvent::UsageReport(results));
        };

        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(publish());
        } else {
            std::thread::spawn(move || {
                if let Ok(runtime) = tokio::runtime::Runtime::new() {
                    runtime.block_on(publish());
                }
            });
        }
    }
    pub(in crate::tui::app) fn compute_streaming_tps(&self) -> Option<f32> {
        if self.streaming.streaming_tps_incomplete || self.cost.remote_call.tps_incomplete() {
            return None;
        }
        let elapsed_secs = self.streaming.streaming_tps_observed_elapsed.as_secs_f32();
        let total_tokens = self.streaming.streaming_tps_observed_output_tokens;
        if elapsed_secs > 0.1 && total_tokens > 0 {
            Some(total_tokens as f32 / elapsed_secs)
        } else {
            None
        }
    }
}
