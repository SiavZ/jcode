// Purpose: Update the counters of the current request at its boundaries, on retries and on each live report.
// Invariants: Rebuild from the totals before the call, never from positive deltas. A rollback keeps the spend and withdraws the prompt.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/serverless_serving.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// └── crates/jcode-tui/src/tui/render_state.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn mark_stream_usage_call_boundary(&mut self) {
        self.kv_cache.pending_kv_cache_request = None;
        self.reset_usage_attempt();
        self.cost.remote_call.prompt_invalidated = false;
    }

    /// Daemon network recovery skips RetryRollback when no draft was rendered.
    /// A usage frame can still have arrived. Repeated notices during backoff
    /// must not reset a fresh attempt or undo a response accepted before tools.
    pub(in crate::tui::app) fn retry_provisional_remote_usage(&mut self, seen: &mut u64) {
        let call = &self.cost.remote_call;
        if !self.is_replay && !call.closed && !call.message_ended && call.prior_tokens.is_some() {
            self.rollback_usage_attempt();
            *seen = 0;
        }
    }

    /// A retry keeps the prompt signature and any compaction fence, but not
    /// the previous connection's wire evidence, serving route or preview.
    pub(in crate::tui::app) fn rollback_usage_attempt(&mut self) {
        self.serving_route = None;
        self.upstream_provider = None;
        self.pause_streaming_tps(false);
        self.streaming.response_output.reset();
        self.restore_remote_prompt(true);
        self.reset_usage_attempt();
        if let Some(signature) = self
            .kv_cache
            .pending_kv_cache_request
            .as_mut()
            .and_then(|request| request.signature.as_mut())
        {
            signature.wire = Default::default();
        }
    }

    fn reset_usage_attempt(&mut self) {
        let call = &self.cost.remote_call;
        let clear_debug_usage = !call.usage.is_empty();
        let prompt_invalidated = call.prompt_invalidated;
        self.streaming.streaming_tps_incomplete |= call.tps_timed && call.tps_incomplete();
        self.cost.settle_remote_call();
        self.cost.remote_call = RemoteCallCost {
            prompt_invalidated,
            ..Default::default()
        };
        if clear_debug_usage {
            self.broadcast_stream_usage();
        }
        self.expire_hosted_serving();
        self.kv_cache.current_api_usage_recorded = false;
        self.streaming.streaming_output_tokens = 0;
        self.streaming.streaming_usage_call_reset_pending = true;
    }

    pub(in crate::tui::app) fn add_live_tokens(&mut self, input: u64, output: u64) {
        self.cost.observed_tokens = true;
        let live = &mut self.token_accounting;
        let call = &mut self.cost.remote_call;
        call.add(&mut live.total_input_tokens, input);
        call.add(&mut live.total_output_tokens, output);
    }

    pub(in crate::tui::app) fn add_cache_counters(
        &mut self,
        prompt: Option<u64>,
        optimal: Option<u64>,
    ) {
        let live = &mut self.token_accounting;
        let stream = &self.streaming;
        let call = &mut self.cost.remote_call;
        let input = stream.streaming_input_tokens;
        let read = stream.streaming_cache_read_tokens;
        let write = stream.streaming_cache_creation_tokens;
        // A cache-only report is useful evidence but not a measured prompt.
        // With contradictory buckets keep native input, never a heuristic
        // sum or a saturated value. Unknown denominators stay unknown.
        let observed = prompt.unwrap_or_else(|| {
            live.cache_prompt_incomplete = true;
            if input > 0 {
                input
            } else {
                read.unwrap_or(0)
                    .checked_add(write.unwrap_or(0))
                    .unwrap_or(0)
            }
        });
        call.add(&mut live.total_cache_prompt_tokens, observed);
        call.add(&mut live.total_cache_reported_input_tokens, input);
        call.add(&mut live.total_cache_read_tokens, read.unwrap_or(0));
        call.add(&mut live.total_cache_creation_tokens, write.unwrap_or(0));
        call.add(
            &mut live.total_cache_optimal_input_tokens,
            optimal.unwrap_or(0),
        );
        // Fork: reads count toward the optimal-read total only when the
        // request had an optimal expectation (0291ff9cfd / ae55071685).
        if optimal.is_some() {
            call.add(&mut live.total_cache_optimal_read_tokens, read.unwrap_or(0));
        }
        live.cache_prompt_incomplete |= call.invalid_tokens;
        live.last_cache_reported_input_tokens = if prompt.is_some() {
            Some(input)
        } else {
            call.usage.input_tokens
        };
        live.last_cache_prompt_tokens = prompt;
        live.last_cache_read_tokens = read;
        live.last_cache_creation_tokens = write;
        live.last_cache_optimal_input_tokens = optimal;
    }

    /// Rebuild from the pre-call totals, not positive deltas. Never replay the
    /// miss diagnostics or revive a baseline invalidated by compaction.
    pub(in crate::tui::app) fn replace_live_snapshot(&mut self, seen: &mut u64) {
        use crate::tui::TuiState;
        self.checkpoint_remote_prompt();
        let call = &mut self.cost.remote_call;
        let [input, output, read, write] = call.usage.counters();
        let has_input = input.is_some();
        let input = input.unwrap_or(0);
        let output = output.unwrap_or(0);
        let (prior, observed) = call.prior_tokens.get_or_insert_with(|| {
            let mut prior = self.token_accounting.clone();
            // A silent MessageEnd can precede the first usage frame.
            if let Some(prompt) = &call.prior_prompt {
                prior.cache_next_optimal_input_tokens = prompt.optimal;
            }
            (prior, self.cost.observed_tokens)
        });
        self.token_accounting = prior.clone();
        self.cost.observed_tokens = *observed;
        let measured = !call.usage.is_empty();
        let cached = read.is_some() || write.is_some();
        // For old live IPC only an explicit transport may explain a cached
        // input count. A replay's final provider is not the original route.
        let cached_sum = read.unwrap_or(0).checked_add(write.unwrap_or(0));
        let checked = if !has_input {
            None
        } else if let Some(prompt) = call.prompt_tokens {
            cached_sum
                .filter(|&sum| {
                    sum <= prompt && (prompt == input || input.checked_add(sum) == Some(prompt))
                })
                .map(|_| prompt)
        } else if self.is_replay {
            (!cached).then_some(input)
        } else {
            call.usage
                .prompt(self.remote_provider_name.as_deref().unwrap_or(""))
                .and_then(|p| p.checked_tokens())
        };
        call.invalid_tokens = checked.is_none();
        call.missing |= checked.is_none();
        if checked.is_none() {
            call.prompt_tokens = None;
        }
        self.streaming.streaming_usage_call_reset_pending = true;
        self.apply_stream_usage_input_report(Some(input), read, write);
        self.streaming.streaming_output_tokens = output;
        self.accumulate_streaming_output_tokens(output, seen);
        if measured {
            self.add_live_tokens(input, output);
        }
        self.reprice_remote_call();
        if !matches!(checked, Some(1..)) || self.cost.remote_call.prompt_invalidated {
            // Keep native buckets, even on partial snapshots, without turning
            // them into a fresh prompt. A valid late correction can still
            // restore this request's original (not renewed) timestamp.
            if cached {
                self.add_cache_counters(checked, None);
            }
            let explicit_zero = checked == Some(0) && !self.cost.remote_call.prompt_invalidated;
            self.withdraw_stream_prompt();
            if explicit_zero {
                self.cost.remote_call.prompt_tokens = Some(0);
                self.streaming.streaming_context_stale = false;
                self.last_turn_input_tokens = Some(0);
            }
            return;
        }
        if self.kv_cache.current_api_usage_recorded {
            if cached {
                self.add_cache_counters(
                    checked,
                    self.token_accounting.cache_next_optimal_input_tokens,
                );
            }
            let reusable = self.stream_reusable_tokens();
            self.token_accounting.cache_next_optimal_input_tokens = None;
            let baseline = self
                .kv_cache
                .kv_cache_baseline
                .take()
                .or_else(|| self.cost.remote_call.withdrawn_baseline.take().map(|b| *b));
            let Some(mut baseline) = baseline.filter(|b| {
                b.cache_generation == self.kv_cache.cache_generation
                    && b.session_id == self.kv_cache_session_id()
            }) else {
                self.withdraw_stream_prompt();
                return;
            };
            baseline.input_tokens = reusable;
            self.kv_cache.kv_cache_baseline = Some(baseline);
            self.token_accounting.cache_next_optimal_input_tokens = Some(reusable);
        } else if !self.record_completed_stream_cache_usage() {
            return;
        }
        self.last_turn_input_tokens = checked;
        if self.stream_reusable_tokens() == 0 {
            self.retire_cache_baseline();
            return;
        }
        self.last_api_completed = self
            .kv_cache
            .kv_cache_baseline
            .as_ref()
            .map(|b| b.completed_at);
        self.last_api_completed_provider = Some(<Self as TuiState>::provider_name(self));
        self.last_api_completed_model = Some(<Self as TuiState>::provider_model(self));
    }
}
