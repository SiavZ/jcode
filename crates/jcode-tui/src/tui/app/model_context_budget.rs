// Purpose: Synchronize context windows with compaction and apply per-call usage measurements.
// Invariants: Keep a server window for unknown models and clear stale cache counts at call boundaries.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-provider-core/src/catalog_metadata.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/provider.rs
// └── crates/jcode-tui/src/tui/app.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn update_context_limit_for_model(
        &mut self,
        model: &str,
        server_context_window: Option<u64>,
    ) {
        // Prefer the window the server resolved. A remote client's own provider is
        // an inert placeholder with no model catalog, and the static resolver has
        // no entry for a model it does not recognise, so both answer the generic
        // default. Measured: `stealth/space-bunny-alpha@Stealth` has a catalog
        // entry with context_length 1000000, and the panel showed 200000 because
        // the number never crossed the wire.
        let limit = match server_context_window {
            Some(window) => window as usize,
            None if self.is_remote => {
                // The static catalog resolves the models it knows, so keep using
                // it. What must not happen is the final fallback: for a model
                // chosen server-side it is not in the catalog, and the client's
                // own provider is an inert placeholder whose context_window()
                // is the generic 200_000 default. Substituting that over a value
                // the server already reported correctly is how a 1M route went
                // back to displaying 200000. The server is the source of truth
                // for an unknown model, so leave the last reported value alone
                // instead of overwriting it with the default.
                crate::provider::context_limit_for_model_with_provider(
                    model,
                    self.remote_provider_name.as_deref(),
                )
                .unwrap_or(self.context_limit as usize)
            }
            None => self.provider.context_window(),
        };
        self.context_limit = limit as u64;
        self.context_warning_shown = false;

        // Also update compaction manager's budget
        {
            let compaction = self.registry.compaction();
            if let Ok(mut manager) = compaction.try_write() {
                manager.set_budget_for_provider(
                    self.prompt_budget_for_context_limit(limit),
                    self.provider.name(),
                );
            };
        }
    }

    /// Assign the panel's context window and keep the compaction budget in step
    /// with it.
    ///
    /// Assigning `context_limit` directly updates the panel but skips the
    /// budget sync, so the two can disagree: a correct panel with a stale
    /// compaction trigger that fires about five times too early on a 1M route.
    /// Every direct assignment should come through here.
    pub(in crate::tui::app) fn set_context_limit_and_sync_budget(&mut self, limit: usize) {
        self.context_limit = limit as u64;
        self.context_warning_shown = false;
        let compaction = self.registry.compaction();
        if let Ok(mut manager) = compaction.try_write() {
            manager.set_budget_for_provider(
                self.prompt_budget_for_context_limit(limit),
                self.provider.name(),
            );
        };
    }

    fn prompt_budget_for_context_limit(&self, limit: usize) -> usize {
        let metadata = if self.is_remote {
            if jcode_provider_core::provider_key_from_hint(self.remote_provider_name.as_deref())
                != Some("copilot")
            {
                return limit;
            }
            self.remote_provider_model
                .as_deref()
                .and_then(jcode_provider_core::copilot_model_metadata)
        } else {
            self.provider.model_metadata(&self.provider.model())
        };
        metadata
            .and_then(|metadata| metadata.max_input_tokens)
            .filter(|budget| *budget > 0)
            .unwrap_or(limit)
            .min(limit)
    }

    pub(in crate::tui::app) fn effective_context_tokens_from_usage(
        &self,
        input_tokens: u64,
        cache_read_input_tokens: Option<u64>,
        cache_creation_input_tokens: Option<u64>,
    ) -> u64 {
        let provider_name = if self.is_remote {
            self.remote_provider_name.clone().unwrap_or_default()
        } else {
            self.provider.name().to_string()
        };

        // Shared heuristic (jcode-compaction-core): keeps the sidebar figure
        // consistent with the compaction manager's observed-token feed.
        crate::compaction::effective_context_tokens_from_usage(
            &provider_name,
            input_tokens,
            cache_read_input_tokens,
            cache_creation_input_tokens,
        )
    }

    pub(in crate::tui::app) fn current_stream_context_tokens(&self) -> Option<u64> {
        if self.streaming.streaming_input_tokens == 0 {
            return None;
        }
        // After a compaction event the last usage report describes the old,
        // pre-compaction message list; report "unknown" so the UI falls back
        // to the local estimate over the new active messages (issue #441).
        if self.streaming.streaming_context_stale {
            return None;
        }
        Some(self.effective_context_tokens_from_usage(
            self.streaming.streaming_input_tokens,
            self.streaming.streaming_cache_read_tokens,
            self.streaming.streaming_cache_creation_tokens,
        ))
    }

    /// Apply a provider usage report's input/cache counters to the streaming
    /// state, with per-call reset semantics.
    ///
    /// Providers merge `Option` cache counters across repeated snapshots of
    /// the *same* call, but the first report of a *new* call must replace the
    /// counters wholesale: some gateways (e.g. deepseek via opencode-go) only
    /// report `cache_read_input_tokens` on some calls, and a stale cache-read
    /// figure from a previous call would otherwise be added on top of the new
    /// call's input tokens, inflating the context display (issue #441).
    ///
    /// Returns true when any input/cache counter changed.
    pub(in crate::tui::app) fn apply_stream_usage_input_report(
        &mut self,
        input_tokens: Option<u64>,
        cache_read_input_tokens: Option<u64>,
        cache_creation_input_tokens: Option<u64>,
    ) -> bool {
        let mut usage_changed = false;
        let has_any_report = input_tokens.is_some()
            || cache_read_input_tokens.is_some()
            || cache_creation_input_tokens.is_some();
        if self.streaming.streaming_usage_call_reset_pending && has_any_report {
            self.streaming.streaming_usage_call_reset_pending = false;
            self.streaming.streaming_cache_read_tokens = None;
            self.streaming.streaming_cache_creation_tokens = None;
            usage_changed = true;
        }
        if let Some(input) = input_tokens {
            self.streaming.streaming_input_tokens = input;
            usage_changed = true;
        }
        if cache_read_input_tokens.is_some() {
            self.streaming.streaming_cache_read_tokens = cache_read_input_tokens;
            usage_changed = true;
        }
        if cache_creation_input_tokens.is_some() {
            self.streaming.streaming_cache_creation_tokens = cache_creation_input_tokens;
            usage_changed = true;
        }
        if usage_changed {
            // Fresh provider usage describes the current active message list
            // again, so the stream-derived context figure is trustworthy.
            self.streaming.streaming_context_stale = false;
        }
        usage_changed
    }

    /// Mark the start of a new provider API call for usage accounting: the
    /// next usage report replaces (rather than merges into) the cache
    /// counters. See [`Self::apply_stream_usage_input_report`].
    pub(in crate::tui::app) fn mark_stream_usage_call_boundary(&mut self) {
        self.kv_cache.current_api_usage_recorded = false;
        self.cost.remote_call = None;
        self.streaming.streaming_usage_call_reset_pending = true;
    }

    pub(in crate::tui::app) fn update_compaction_usage_from_stream(&mut self) {
        if self.is_remote || !self.provider.uses_jcode_compaction() {
            return;
        }
        let Some(tokens) = self.current_stream_context_tokens() else {
            return;
        };
        let compaction = self.registry.compaction();
        if let Ok(mut manager) = compaction.try_write() {
            manager.update_observed_input_tokens(tokens);
        };
    }
}
