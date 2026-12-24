// Purpose: Roll completed stream usage into prompt totals and the next reusable cache baseline.
// Invariants: Ignore pending resets and previously recorded usage. Keep missing telemetry distinct from zero reads.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_misses.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app_kv_cache_summary.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/local/usage.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_attribution.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// └── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_yield.rs
use super::*;

impl App {
    pub(in crate::tui) fn record_completed_stream_cache_usage(&mut self) -> bool {
        // A request boundary intentionally retains the last context counters
        // until fresh usage arrives. Cancellation before that first report
        // must not bill or compare those previous-request counters again.
        if self.streaming.streaming_usage_call_reset_pending
            || self.streaming.streaming_context_stale
            || self.cost.remote_call.prompt_invalidated
        {
            return false;
        }
        let has_cache_telemetry = self.streaming.streaming_cache_read_tokens.is_some()
            || self.streaming.streaming_cache_creation_tokens.is_some();
        if self.kv_cache.current_api_usage_recorded {
            return false;
        }
        if self.streaming.streaming_input_tokens == 0
            && self.streaming.streaming_cache_read_tokens.unwrap_or(0) == 0
            && self.streaming.streaming_cache_creation_tokens.unwrap_or(0) == 0
        {
            return false;
        }

        let optimal_input_tokens = self.token_accounting.cache_next_optimal_input_tokens;
        self.token_accounting.current_request_has_optimal = false;
        // Context size includes the uncached tail, but the next cache-read
        // expectation must stop at the boundary actually read or written.
        let effective_prompt_tokens = self.stream_prompt_tokens();
        let reusable_tokens = self.stream_reusable_tokens();
        self.token_accounting.cache_next_optimal_input_tokens = Some(reusable_tokens);

        let request = self
            .kv_cache
            .pending_kv_cache_request
            .take()
            .unwrap_or_else(|| self.fallback_pending_kv_cache_request());
        self.kv_cache.current_api_usage_recorded = true;

        self.record_kv_cache_miss_sample(&request);

        let baseline_session_id = self.kv_cache_session_id();

        if has_cache_telemetry {
            // add_cache_counters also adds the fork's optimal-read total.
            self.add_cache_counters(Some(effective_prompt_tokens), optimal_input_tokens);
            self.token_accounting.current_request_has_optimal = optimal_input_tokens.is_some();
        }

        self.log_kv_cache_usage_summary(&request, optimal_input_tokens, effective_prompt_tokens);

        self.kv_cache.kv_cache_baseline = Some(KvCacheBaseline {
            session_id: baseline_session_id,
            cache_generation: request.cache_generation,
            input_tokens: reusable_tokens,
            completed_at: Instant::now(),
            utc_day: request.utc_day,
            cache_ttl_secs: request.cache_ttl_secs,
            provider: request.provider,
            model: request.model,
            upstream_provider: request.upstream_provider,
            account: request.account,
            signature: request.signature,
        });
        true
    }

    pub(super) fn fallback_pending_kv_cache_request(&self) -> PendingKvCacheRequest {
        PendingKvCacheRequest {
            started_at: None,
            utc_day: crate::kv_cache_monitor::utc_day_now(),
            turn_number: self
                .display_messages
                .iter()
                .filter(|message| message.role == "user")
                .count()
                .max(1),
            call_index: 1,
            cache_ttl_secs: crate::tui::cache_ttl_for_provider_model(
                &self.kv_cache_provider_name(),
                Some(&self.kv_cache_provider_model()),
            ),
            provider: self.kv_cache_provider_name(),
            model: self.kv_cache_provider_model(),
            upstream_provider: self.upstream_provider.clone(),
            account: self.kv_cache_account(),
            signature: None,
            baseline_messages_prefix_matches: None,
            baseline: self.kv_cache_baseline_for_current_session(),
            cache_generation: self.kv_cache.cache_generation,
        }
    }
}
