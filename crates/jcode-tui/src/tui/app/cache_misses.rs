// Purpose: Classify measured cache loss and explain significant misses in the transcript.
// Invariants: Require a baseline and reported reads, bound samples and commit buffered output before a notice.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/cache_misses.rs
// ├── crates/jcode-base/src/cache_invalidation.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/app_cache_prefix.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/cache_misses.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// └── crates/jcode-tui/src/tui/app/remote/server_events/cache_miss.rs
use super::*;

impl App {
    pub(super) const KV_CACHE_OPTIMAL_OK_PCT: u8 = 85;
    #[cfg(test)]
    pub(super) fn kv_cache_min_missed_tokens(provider: &str) -> u64 {
        crate::kv_cache_monitor::min_missed_tokens_for_provider(provider)
    }
    pub(super) const KV_CACHE_MAX_MISS_SAMPLES: usize = 12;

    pub(super) fn record_kv_cache_miss_sample(&mut self, request: &PendingKvCacheRequest) {
        // A first fill without a reusable-prefix baseline is not a proven
        // cache loss, even with an explicit zero read. Do not label it a miss.
        let Some(baseline) = request.baseline.as_ref() else {
            return;
        };
        let expected_tokens = baseline.input_tokens;
        if expected_tokens == 0 {
            return;
        }

        // Missing telemetry is not an explicit cache miss. Write-only usage
        // and providers omitting cached_tokens must not trigger harness alarms.
        let Some(read_tokens) = self.streaming.streaming_cache_read_tokens else {
            return;
        };
        let missed_tokens = expected_tokens.saturating_sub(read_tokens);
        let is_miss =
            self.kv_cache
                .kv_cache_tail
                .is_miss(&request.provider, expected_tokens, read_tokens);
        self.kv_cache.kv_cache_tail.observe(
            &request.provider,
            expected_tokens,
            read_tokens,
            is_miss,
        );
        if !is_miss {
            return;
        }

        let optimal_pct = ratio_pct(read_tokens, expected_tokens);
        let reason =
            self.classify_kv_cache_miss_reason(request, baseline, read_tokens, optimal_pct);
        // Compare the previous reusable prefix, not the current prompt's new
        // tail. Keep the absolute tolerance for provider block rounding, but
        // do not hide substantial losses merely because a large cache is >85% warm.

        self.kv_cache.kv_cache_miss_samples.push(KvCacheMissSample {
            turn_number: request.turn_number,
            call_index: request.call_index,
            missed_tokens,
            reason,
        });
        if self.kv_cache.kv_cache_miss_samples.len() > Self::KV_CACHE_MAX_MISS_SAMPLES {
            let overflow =
                self.kv_cache.kv_cache_miss_samples.len() - Self::KV_CACHE_MAX_MISS_SAMPLES;
            self.kv_cache.kv_cache_miss_samples.drain(0..overflow);
        }

        self.maybe_push_kv_cache_miss_notice(
            request,
            reason,
            missed_tokens,
            read_tokens,
            expected_tokens,
            baseline.completed_at,
        );
    }

    /// Surface explicit, meaningful cache loss as soon as usage is known.
    /// Expected route changes and expiry are informational, not harness blame.
    /// Documented harness invalidations are attributed to their source.
    pub(super) fn maybe_push_kv_cache_miss_notice(
        &mut self,
        request: &PendingKvCacheRequest,
        reason: KvCacheMissReason,
        missed_tokens: u64,
        read_tokens: u64,
        expected_tokens: u64,
        baseline_completed_at: Instant,
    ) {
        if !crate::config::config().features.kv_cache_miss_notices {
            return;
        }
        let detail = Self::kv_cache_miss_detail(
            request,
            reason,
            expected_tokens,
            read_tokens,
            baseline_completed_at,
        );
        let detail = detail.as_str();

        let token_label = crate::kv_cache_monitor::format_token_count(missed_tokens);

        // Documented invalidation between the baseline and now: expected
        // resend, attribute instead of alarm.
        let harness_change = matches!(
            reason,
            KvCacheMissReason::HarnessSystemChanged
                | KvCacheMissReason::HarnessToolsChanged
                | KvCacheMissReason::HarnessPrefixChanged
        );
        let usage = format!(
            "turn {} call {}: {} cached / {} expected tokens",
            request.turn_number,
            request.call_index,
            crate::kv_cache_monitor::format_token_count(read_tokens),
            crate::kv_cache_monitor::format_token_count(expected_tokens)
        );
        if harness_change
            && let Some(cause) = crate::cache_invalidation::most_recent_since(baseline_completed_at)
        {
            self.push_kv_cache_notice(format!(
                "ℹ️ KV cache refresh [{}] {}: ~{} tokens resent ({}).",
                cause.source, usage, token_label, detail,
            ));
            return;
        }

        let agent_matched = matches!(
            reason,
            KvCacheMissReason::LowRead | KvCacheMissReason::ZeroRead
        ) && Self::kv_cache_checked_prefix_unchanged(request);
        let tags = request.wire().tags(agent_matched);
        self.push_kv_cache_notice(format!(
            "{} KV cache miss [{}]{} {}: ~{} tokens resent ({}). See KV_CACHE_USAGE in logs.",
            if harness_change { "⚠️" } else { "ℹ️" },
            reason.label(),
            tags,
            usage,
            token_label,
            detail,
        ));
    }

    /// Specific, human-readable cause: what changed (from -> to) and the
    /// timing evidence. Shares wording with the daemon-side monitor.
    pub(super) fn kv_cache_miss_detail(
        request: &PendingKvCacheRequest,
        reason: KvCacheMissReason,
        expected_tokens: u64,
        read_tokens: u64,
        baseline_completed_at: Instant,
    ) -> String {
        use crate::kv_cache_monitor::MissReason as M;
        let shared = match reason {
            KvCacheMissReason::Compaction => {
                return "context was compacted; rebuilding the cache is expected".to_string();
            }
            KvCacheMissReason::Unknown => {
                return "provider reused less of the previous prefix; cache read telemetry was incomplete"
                    .to_string();
            }
            KvCacheMissReason::ProviderSwitch => M::ProviderSwitch,
            KvCacheMissReason::AccountSwitch => M::AccountSwitch,
            KvCacheMissReason::ModelSwitch => M::ModelSwitch,
            KvCacheMissReason::UpstreamSwitch => M::UpstreamSwitch,
            KvCacheMissReason::Expired => M::Expired,
            KvCacheMissReason::DailyRollover => M::DailyRollover,
            KvCacheMissReason::HarnessSystemChanged => M::SystemChanged,
            KvCacheMissReason::HarnessToolsChanged => M::ToolsChanged,
            KvCacheMissReason::HarnessPrefixChanged => M::PrefixChanged,
            KvCacheMissReason::ZeroRead => M::ZeroRead,
            KvCacheMissReason::LowRead => M::LowRead,
        };
        if let Some(detail) = request.wire().change_detail(shared) {
            return detail.into();
        }
        let baseline = request.baseline.as_ref();
        let first_changed_message = baseline
            .and_then(|baseline| baseline.signature.as_ref())
            .zip(request.signature.as_ref())
            .and_then(|(previous, current)| {
                let common = Self::kv_cache_common_prefix_messages(current, previous);
                (common < previous.message_count).then_some(common)
            });
        let ttl_is_estimate = baseline
            .is_some_and(|baseline| crate::provider::cache_ttl_is_estimate(&baseline.provider));
        crate::kv_cache_monitor::describe_miss(
            shared,
            &crate::kv_cache_monitor::MissContext {
                old_provider: baseline.map_or("?", |b| b.provider.as_str()),
                new_provider: &request.provider,
                old_model: baseline.map_or("?", |b| b.model.as_str()),
                new_model: &request.model,
                old_account: baseline.and_then(|b| b.account.as_deref()),
                new_account: request.account.as_deref(),
                old_upstream: baseline.and_then(|b| b.upstream_provider.as_deref()),
                new_upstream: request.upstream_provider.as_deref(),
                idle_secs: request
                    .started_at
                    .and_then(|start| start.checked_duration_since(baseline_completed_at))
                    .map(|idle| idle.as_secs()),
                ttl_secs: baseline.and_then(|b| b.cache_ttl_secs),
                ttl_is_estimate,
                expected_tokens,
                read_tokens,
                first_changed_message,
            },
        )
    }

    /// Push a cache diagnostic after committing any buffered streaming text.
    pub(in crate::tui) fn push_kv_cache_notice(&mut self, message: String) {
        self.commit_pending_streaming_assistant_message();
        self.push_display_message(DisplayMessage::system(message));
    }

    pub(super) fn classify_kv_cache_miss_reason(
        &self,
        request: &PendingKvCacheRequest,
        baseline: &KvCacheBaseline,
        read_tokens: u64,
        optimal_pct: u8,
    ) -> KvCacheMissReason {
        if baseline.provider != request.provider {
            return KvCacheMissReason::ProviderSwitch;
        }
        if baseline.account.is_some()
            && request.account.is_some()
            && baseline.account != request.account
        {
            return KvCacheMissReason::AccountSwitch;
        }
        if baseline.model != request.model {
            return KvCacheMissReason::ModelSwitch;
        }
        if baseline.upstream_provider.is_some()
            && request.upstream_provider.is_some()
            && baseline.upstream_provider != request.upstream_provider
        {
            return KvCacheMissReason::UpstreamSwitch;
        }

        if let Some(ttl_secs) = baseline.cache_ttl_secs
            && !crate::provider::cache_ttl_is_estimate(&baseline.provider)
            && request
                .started_at
                .and_then(|start| start.checked_duration_since(baseline.completed_at))
                .is_some_and(|age| age >= Duration::from_secs(ttl_secs))
        {
            return KvCacheMissReason::Expired;
        }

        if let (Some(previous), Some(current)) = (&baseline.signature, &request.signature) {
            if previous.system_static_hash != current.system_static_hash {
                return KvCacheMissReason::HarnessSystemChanged;
            }
            if previous.tools_hash != current.tools_hash
                || previous.tool_count != current.tool_count
            {
                return KvCacheMissReason::HarnessToolsChanged;
            }
        }

        use crate::kv_cache_monitor::MissReason;
        match request.wire().changed() {
            Some(MissReason::SystemChanged) => return KvCacheMissReason::HarnessSystemChanged,
            Some(MissReason::ToolsChanged) => return KvCacheMissReason::HarnessToolsChanged,
            Some(MissReason::PrefixChanged) => return KvCacheMissReason::HarnessPrefixChanged,
            _ => {}
        }
        if request.baseline_messages_prefix_matches == Some(false) {
            return KvCacheMissReason::HarnessPrefixChanged;
        }

        if baseline.utc_day != request.utc_day
            && crate::kv_cache_monitor::provider_rolls_cache_daily(&request.provider)
        {
            return KvCacheMissReason::DailyRollover;
        }

        if self.streaming.streaming_cache_read_tokens.is_none() {
            return KvCacheMissReason::Unknown;
        }
        if read_tokens == 0 {
            return KvCacheMissReason::ZeroRead;
        }
        if optimal_pct < Self::KV_CACHE_OPTIMAL_OK_PCT
            || baseline.input_tokens.saturating_sub(read_tokens)
                > self.kv_cache.kv_cache_tail.tolerance(&request.provider)
        {
            return KvCacheMissReason::LowRead;
        }
        KvCacheMissReason::Unknown
    }
}
