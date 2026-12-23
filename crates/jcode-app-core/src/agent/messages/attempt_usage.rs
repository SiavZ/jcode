// Purpose: Combine counters, model pricing and terminal receipts for one provider attempt.
// Invariants: Discard rolled-back counters and keep response-only usage distinct from complete prompt totals.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent/streaming/usage.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent/cache_monitor.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/stream_lifecycle.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
use crate::agent::{Agent, TokenUsage};
use crate::protocol::UsagePricingStatus;
use std::time::Duration;

impl TokenUsage {
    pub(crate) fn debug_json(&self) -> serde_json::Value {
        serde_json::json!({
            "input": self.input_tokens, "output": self.output_tokens,
            "cache_read": self.cache_read_input_tokens, "cache_write": self.cache_creation_input_tokens,
            "prompt_tokens": self.prompt_tokens, "pricing": self.pricing,
        })
    }
}

/// One provider attempt, not a whole turn. A terminal receipt can arrive on
/// either side of the counters, so only assess coverage when taking a snapshot.
pub(in crate::agent) struct AttemptUsage {
    provider: String,
    requested_model: String,
    pub(in crate::agent) mirror: bool,
    counters: jcode_provider_core::SimpleCompletionUsage,
    pub(in crate::agent) prompt_tokens: Option<u64>,
    receipt: Option<UsagePricingStatus>,
}

impl AttemptUsage {
    pub(in crate::agent) fn for_provider(provider: &dyn crate::provider::Provider) -> Self {
        Self {
            provider: provider.name().to_owned(),
            requested_model: provider.model(),
            mirror: provider.relays_remote_agent_activity(),
            counters: Default::default(),
            prompt_tokens: None,
            receipt: None,
        }
    }

    pub(in crate::agent) fn rollback(&mut self) {
        self.counters = Default::default();
        self.prompt_tokens = None;
        self.receipt = None;
    }

    pub(in crate::agent) fn observe(
        &mut self,
        recorder: &mut crate::agent::streaming::StreamUsageRecorder,
        input: Option<u64>,
        output: Option<u64>,
        read: Option<u64>,
        write: Option<u64>,
    ) -> bool {
        if !self.counters.observe_cumulative(input, output, read, write) {
            return false;
        }
        let provider = &self.provider;
        // A hosted client's mirror isn't another provider response. The
        // gateway agent already observes each underlying attempt separately.
        if !self.mirror {
            recorder.observe(
                provider,
                &self.requested_model,
                self.counters(),
                self.counters.input_includes_cache,
            );
        }
        self.prompt_tokens = self
            .counters
            .prompt(provider)
            .and_then(|p| p.checked_tokens());
        true
    }

    pub(in crate::agent) fn observe_layout(&mut self, inclusive: bool) {
        self.counters.input_includes_cache.get_or_insert(inclusive);
    }

    pub(in crate::agent) fn reusable_tokens(&self) -> u64 {
        if let Some(prompt) = self.counters.prompt(&self.provider) {
            prompt.reusable()
        } else {
            self.counters
                .cache_read_input_tokens
                .unwrap_or(0)
                .saturating_add(self.counters.cache_creation_input_tokens.unwrap_or(0))
        }
    }

    pub(in crate::agent) fn counters(&self) -> [Option<u64>; 4] {
        self.counters.counters()
    }

    pub(in crate::agent) fn is_empty(&self) -> bool {
        self.counters.is_empty()
    }

    pub(in crate::agent) fn has_output(&self) -> bool {
        self.counters.output_tokens.is_some()
    }

    pub(in crate::agent) fn observe_cost(&mut self, nanos: Option<u64>) {
        self.receipt = Some(UsagePricingStatus::observe_receipt(self.receipt, nanos));
    }

    pub(in crate::agent) fn pricing(&self) -> Option<UsagePricingStatus> {
        if self.prompt_tokens.is_none() || !self.has_output() {
            Some(UsagePricingStatus::Partial)
        } else {
            self.receipt
        }
    }

    /// Keep legacy numeric counters for CLI/debug clients. Partial marks
    /// placeholders even if this request never emitted a token event.
    pub(in crate::agent) fn snapshot(&self) -> TokenUsage {
        let [input, output, read, write] = self.counters();
        TokenUsage {
            input_tokens: input.unwrap_or(0),
            output_tokens: output.unwrap_or(0),
            cache_read_input_tokens: read,
            cache_creation_input_tokens: write,
            prompt_tokens: self.prompt_tokens,
            pricing: self.pricing(),
        }
    }

    pub(in crate::agent) fn counter_labels(&self) -> [String; 4] {
        self.counters()
            .map(|n| n.map_or_else(|| "unknown".to_string(), |n| n.to_string()))
    }

    pub(in crate::agent) fn token_summary(&self) -> String {
        let [input, output, read, write] = self.counter_labels();
        let mut summary = format!("[Tokens] upload: {input} download: {output}");
        if self.counters.cache_read_input_tokens.is_some()
            || self.counters.cache_creation_input_tokens.is_some()
        {
            summary.push_str(&format!(" cache_read: {read} cache_write: {write}"));
        }
        if self.pricing() == Some(UsagePricingStatus::Partial) {
            summary.push_str(" (partial)");
        }
        summary
    }
}

impl Agent {
    /// Keep native counters for session statistics and count each cache token
    /// only once in the context gauge and total, including on delegated calls.
    pub(in crate::agent) async fn record_attempt_metrics(&self, usage: &AttemptUsage) {
        if usage.mirror {
            crate::telemetry::ProviderUsage::from(usage.counters()).record_mirrored_session();
        } else if usage.is_empty() {
            // The stream recorder sees only measured attempts. A successful
            // silent call still invalidates the turn and session aggregates.
            crate::telemetry::ProviderUsage::record_observation(
                &usage.provider,
                usage.counters(),
                None,
            );
        }
        crate::session_metrics::record_token_usage(
            &self.session.id,
            usage.prompt_tokens,
            usage.counters.output_tokens,
            usage.mirror,
        );
        // A stream may emit many cumulative reports or roll back. Sample once
        // after validation, keeping legacy estimates out of measured sidecars.
        self.update_compaction_usage_from_stream(
            usage.counters.prompt(&usage.provider).map(|p| p.context()),
        )
        .await;
        if let Some(context) = usage.prompt_tokens {
            crate::session_telemetry::save_context(
                &self.session,
                context,
                Some(self.effective_context_budget().await),
                &usage.provider,
                self.provider.active_resolved_credential(),
                self.provider.serving_oauth_account_label(),
            );
        } else {
            crate::session_telemetry::clear_context(&self.session.id);
        }
    }

    /// Persist only the final attempt's reported counters, never the numeric
    /// placeholders used for backwards-compatible debug snapshots.
    pub(in crate::agent) fn stored_token_usage(
        &self,
        usage: &AttemptUsage,
        elapsed: Duration,
    ) -> Option<crate::session::StoredTokenUsage> {
        crate::session::stored_token_usage(
            &usage.counters,
            usage.prompt_tokens,
            elapsed,
            usage.pricing(),
            usage.mirror,
        )
    }
}
