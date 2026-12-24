// Purpose: Finalize usage, diagnose cache misses and emit turn statistics and context warnings.
// Invariants: Skip stale usage from a previous call and record completed counters before rendering the footer.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// ├── crates/jcode-tui/src/tui/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// └── crates/jcode-tui/src/tui/render_state.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/receipt_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn_usage_tests.rs
// └── crates/jcode-tui/src/tui/app/turn_usage_tests/accepted_prompts.rs
use super::*;
use crate::tui::{TuiState, detect_kv_cache_problem};

impl App {
    pub(in crate::tui::app) fn build_turn_footer(
        &mut self,
        duration: Option<f32>,
    ) -> Option<String> {
        let duration = duration.map(|secs| self.turn_duration_label(secs));
        if self.streaming.streaming_usage_call_reset_pending {
            return duration;
        }
        let mut parts = Vec::new();
        if let Some(label) = duration {
            parts.push(label);
        }
        if let Some(tps) = self.compute_streaming_tps() {
            parts.push(format!("{:.1} tps", tps));
        }
        let call = &self.cost.remote_call;
        let prompt = self.stream_prompt_tokens();
        if call.response_only {
            parts.push("last response".into());
        }
        if call.partial() {
            parts.push("partial usage".into());
        } else if prompt > 0
            || self.streaming.streaming_output_tokens > 0
            || call.prompt_tokens.is_some()
        {
            parts.push(format!(
                "↑{} ↓{}",
                format_tokens(prompt),
                format_tokens(self.streaming.streaming_output_tokens)
            ));
        }
        if let Some(cache) = format_cache_footer(
            self.streaming.streaming_cache_read_tokens,
            self.streaming.streaming_cache_creation_tokens,
        ) {
            parts.push(cache);
        }

        if call.pricing == Some(crate::protocol::UsagePricingStatus::Unpriced) {
            parts.push("unpriced".into());
        } else if (!call.partial() || call.receipt_usd().is_some())
            && (prompt > 0
                || self.streaming.streaming_output_tokens > 0
                || call.receipt_usd().is_some())
            && let Some(cost) = self.response_api_value()
        {
            parts.push(if cost == 0.0 {
                "$0 at API rates".into()
            } else if cost < 0.0001 {
                "<$0.0001 at API rates".into()
            } else {
                format!("≈${cost:.4} at API rates")
            });
        }

        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }

    pub(in crate::tui::app) fn has_streaming_footer_stats(&self) -> bool {
        if self.streaming.streaming_usage_call_reset_pending {
            return false;
        }
        self.cost.remote_call.pricing.is_some()
            || self.streaming.streaming_input_tokens > 0
            || self.streaming.streaming_output_tokens > 0
            || self.streaming.streaming_cache_read_tokens.is_some()
            || self.streaming.streaming_cache_creation_tokens.is_some()
            || self.compute_streaming_tps().is_some()
    }

    pub(in crate::tui::app) fn push_turn_footer(&mut self, duration: Option<f32>) {
        self.log_cache_miss_if_unexpected();
        self.record_completed_stream_cache_usage();

        if !self.streaming.streaming_usage_call_reset_pending
            && let Some(prompt) = self.current_stream_context_tokens().filter(|p| *p > 0)
            && let Some(baseline) = &self.kv_cache.kv_cache_baseline
        {
            self.last_api_completed = Some(baseline.completed_at);
            self.last_api_completed_provider = Some(<Self as TuiState>::provider_name(self));
            self.last_api_completed_model = Some(<Self as TuiState>::provider_model(self));
            self.last_turn_input_tokens = Some(prompt);
        }

        if let Some(footer) = self.build_turn_footer(duration) {
            self.push_display_message(DisplayMessage {
                role: "meta".to_string(),
                content: footer,
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
        }
    }

    /// Log detailed info when an unexpected cache miss occurs (cache write on turn 3+)
    pub(in crate::tui::app) fn log_cache_miss_if_unexpected(&self) {
        if self.streaming.streaming_usage_call_reset_pending
            || self.streaming.streaming_context_stale
        {
            return;
        }
        let user_turn_count = self
            .display_messages
            .iter()
            .filter(|m| m.role == "user")
            .count();

        let provider = <Self as TuiState>::provider_name(self);
        let upstream_provider = self.upstream_provider();
        let cache_ttl = self.cache_ttl_status();
        let cache_problem = detect_kv_cache_problem(
            &provider,
            upstream_provider,
            user_turn_count,
            self.streaming.streaming_input_tokens,
            self.streaming.streaming_cache_read_tokens,
            self.streaming.streaming_cache_creation_tokens,
            cache_ttl.as_ref(),
        );

        if let Some(problem) = cache_problem {
            // Collect context for debugging
            let session_id = self.session_id().to_string();
            let model = <Self as TuiState>::provider_model(self);
            let input_tokens = self.streaming.streaming_input_tokens;
            let output_tokens = self.streaming.streaming_output_tokens;

            // Format as Option to distinguish None vs Some(0)
            let cache_creation_dbg =
                format!("{:?}", self.streaming.streaming_cache_creation_tokens);
            let cache_read_dbg = format!("{:?}", self.streaming.streaming_cache_read_tokens);

            // Count message types in conversation
            let mut user_msgs = 0;
            let mut assistant_msgs = 0;
            let mut tool_msgs = 0;
            let mut other_msgs = 0;
            for msg in &self.display_messages {
                match msg.role.as_str() {
                    "user" => user_msgs += 1,
                    "assistant" => assistant_msgs += 1,
                    "tool_result" | "tool_use" => tool_msgs += 1,
                    _ => other_msgs += 1,
                }
            }

            crate::logging::warn(&format!(
                "CACHE_MISS: {} on turn {} | \
                 cache_creation={} cache_read={} | \
                 input={} output={} affected={:?} | \
                 session={} provider={} upstream={:?} model={} | \
                 msgs: user={} assistant={} tool={} other={}",
                problem.log_reason(),
                user_turn_count,
                cache_creation_dbg,
                cache_read_dbg,
                input_tokens,
                output_tokens,
                problem.affected_tokens,
                session_id,
                provider,
                upstream_provider,
                model,
                user_msgs,
                assistant_msgs,
                tool_msgs,
                other_msgs
            ));
        }
    }

    /// Check if approaching context limit and show warning
    pub(in crate::tui::app) fn check_context_warning(&mut self, input_tokens: u64) {
        let usage_percent = (input_tokens as f64 / self.context_limit as f64) * 100.0;

        // Warn at 70%, 80%, 90%
        if !self.context_warning_shown && usage_percent >= 70.0 {
            let warning = format!(
                "\n⚠️  Context usage: {:.0}% ({}/{}k tokens) - compaction approaching\n\n",
                usage_percent,
                input_tokens / 1000,
                self.context_limit / 1000
            );
            self.append_streaming_text(&warning);
            self.context_warning_shown = true;
        } else if self.context_warning_shown && usage_percent >= 80.0 {
            // Reset to show 80% warning
            if usage_percent < 85.0 {
                let warning = format!(
                    "\n⚠️  Context usage: {:.0}% - compaction imminent\n\n",
                    usage_percent
                );
                self.append_streaming_text(&warning);
            }
        }
    }
}
