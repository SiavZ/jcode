// Purpose: Capture remote request signatures and warn when a previously warm baseline expires.
// Invariants: Match session, generation and route. Suppress estimated expiries and duplicate notices for the same baseline.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/response_output.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// └── crates/jcode-tui/src/tui/status_rows.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/progress.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_attribution.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// └── crates/jcode-tui/src/tui/app/tui_state_activity.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn begin_remote_kv_cache_request(
        &mut self,
        signature: KvCacheRequestSignature,
    ) {
        self.streaming.response_output.reset();
        let turn_number = self
            .display_messages
            .iter()
            .filter(|message| message.role == "user")
            .count()
            .max(1);
        if self.kv_cache.kv_cache_turn_number == Some(turn_number) {
            self.kv_cache.kv_cache_turn_call_index = self
                .kv_cache
                .kv_cache_turn_call_index
                .saturating_add(1)
                .max(1);
        } else {
            self.kv_cache.kv_cache_turn_number = Some(turn_number);
            self.kv_cache.kv_cache_turn_call_index = 1;
        }

        let baseline = self.kv_cache_baseline_for_current_session();
        self.maybe_push_cold_cache_warning(
            turn_number,
            self.kv_cache.kv_cache_turn_call_index,
            baseline.as_ref(),
        );
        self.pause_streaming_tps(false);
        self.mark_stream_usage_call_boundary();
        let ttl = crate::tui::cache_ttl_for_provider_model(
            &self.kv_cache_provider_name(),
            Some(&self.kv_cache_provider_model()),
        );
        self.stage_remote_cache_request(signature, ttl, baseline);
    }

    pub(super) fn stage_remote_cache_request(
        &mut self,
        signature: KvCacheRequestSignature,
        cache_ttl_secs: Option<u64>,
        baseline: Option<KvCacheBaseline>,
    ) {
        let baseline_messages_prefix_matches = baseline
            .as_ref()
            .and_then(|baseline| baseline.signature.as_ref())
            .map(|previous| Self::kv_cache_signatures_prefix_match(&signature, previous));
        self.kv_cache.pending_kv_cache_request = Some(PendingKvCacheRequest {
            started_at: Some(Instant::now()),
            utc_day: crate::kv_cache_monitor::utc_day_now(),
            turn_number: self.kv_cache.kv_cache_turn_number.unwrap_or(1),
            call_index: self.kv_cache.kv_cache_turn_call_index,
            cache_ttl_secs,
            provider: self.kv_cache_provider_name(),
            model: self.kv_cache_provider_model(),
            upstream_provider: self.upstream_provider.clone(),
            account: self.kv_cache_account(),
            signature: Some(signature),
            baseline_messages_prefix_matches,
            baseline,
            cache_generation: self.kv_cache.cache_generation,
        });
    }

    /// Session id the next KV-cache baseline should be tagged with.
    ///
    /// A single `App` can stream several sessions over its lifetime (remote
    /// session switches, local handoffs). The baseline must only be compared
    /// against requests from the same session, so we capture the active id here.
    pub(super) fn kv_cache_session_id(&self) -> Option<String> {
        if self.is_remote {
            self.remote_session_id.clone()
        } else {
            Some(self.session.id.clone())
        }
    }

    /// Return the stored baseline only when it belongs to the active session.
    ///
    /// Diffing a request against a baseline captured for a different (often
    /// larger) session makes the new history look like a broken prefix and
    /// emits a spurious `harness:_prefix_changed` miss. Treat a foreign baseline
    /// as absent (warmup) instead.
    pub(super) fn kv_cache_baseline_for_current_session(&self) -> Option<KvCacheBaseline> {
        let baseline = self.kv_cache.kv_cache_baseline.clone()?;
        let current = self.kv_cache_session_id();
        if baseline.session_id == current
            && baseline.cache_generation == self.kv_cache.cache_generation
        {
            Some(baseline)
        } else {
            None
        }
    }

    pub(super) fn maybe_push_cold_cache_warning(
        &mut self,
        turn_number: usize,
        call_index: u16,
        baseline: Option<&KvCacheBaseline>,
    ) {
        if turn_number <= 1 || call_index != 1 {
            return;
        }
        let Some(baseline) = baseline else {
            return;
        };
        self.push_cold_cache_warning_for_baseline(baseline, ColdCacheWarningTrigger::RequestStart);
    }

    /// Idle-tick counterpart of [`Self::maybe_push_cold_cache_warning`]: warn
    /// in the transcript the moment the prompt-cache TTL expires while the
    /// session sits idle, instead of only after the user submits the next
    /// message and the miss is already unavoidable. Returns true when a
    /// warning was pushed so the tick loop can request a redraw.
    pub(in crate::tui) fn maybe_push_idle_cold_cache_warning(&mut self) -> bool {
        if self.is_processing {
            return false;
        }
        // Cheap per-tick gates first: this runs on every tick (up to animation
        // cadence), and the baseline clone below can carry a full request
        // signature, so bail before cloning whenever possible.
        {
            let Some(baseline) = self.kv_cache.kv_cache_baseline.as_ref() else {
                return false;
            };
            if self.kv_cache.cold_cache_warned_baseline_completed_at == Some(baseline.completed_at)
                || crate::provider::cache_ttl_is_estimate(&baseline.provider)
            {
                return false;
            }
            let Some(ttl_secs) = baseline.cache_ttl_secs else {
                return false;
            };
            if baseline.completed_at.elapsed().as_secs() < ttl_secs {
                return false;
            }
        }
        // Turn-1 sessions have no meaningful warm prefix to lose; mirror the
        // request-start gate.
        let user_turns = self
            .display_messages
            .iter()
            .filter(|message| message.role == "user")
            .count();
        if user_turns < 1 {
            return false;
        }
        let Some(baseline) = self.kv_cache_baseline_for_current_session() else {
            return false;
        };
        self.push_cold_cache_warning_for_baseline(&baseline, ColdCacheWarningTrigger::IdleExpiry)
    }

    /// Push the cold-cache transcript warning if `baseline`'s TTL has expired
    /// and this cold period has not been warned about yet. Returns true when
    /// a warning was pushed.
    pub(super) fn push_cold_cache_warning_for_baseline(
        &mut self,
        baseline: &KvCacheBaseline,
        trigger: ColdCacheWarningTrigger,
    ) -> bool {
        // An elapsed estimate is not evidence of eviction. Also never warn
        // about a previous route's cache after switching provider or model.
        if crate::provider::cache_ttl_is_estimate(&baseline.provider)
            || baseline.provider != self.kv_cache_provider_name()
            || baseline.model != self.kv_cache_provider_model()
        {
            return false;
        }
        let Some(ttl_secs) = baseline.cache_ttl_secs else {
            return false;
        };
        let age_secs = baseline.completed_at.elapsed().as_secs();
        if age_secs < ttl_secs {
            return false;
        }
        // Warn at most once per cache write (the baseline's completed_at is
        // refreshed by every completed call, which re-arms the warning).
        if self.kv_cache.cold_cache_warned_baseline_completed_at == Some(baseline.completed_at) {
            return false;
        }
        self.kv_cache.cold_cache_warned_baseline_completed_at = Some(baseline.completed_at);

        let expired_ago_secs = age_secs.saturating_sub(ttl_secs);
        let tokens = baseline.input_tokens;
        let token_label = if tokens >= 1_000_000 {
            format!("{:.1}M", tokens as f64 / 1_000_000.0)
        } else if tokens >= 1_000 {
            format!("{}K", tokens / 1_000)
        } else {
            tokens.to_string()
        };
        // Keep this to a single short line. The idle trigger fires the moment
        // the TTL expires, so an "N ago" detail would always read ~0s there;
        // the request-start fallback can fire long after expiry (e.g.
        // suspended TUI), where the age is genuinely informative.
        let message = match trigger {
            ColdCacheWarningTrigger::IdleExpiry => format!(
                "🧊 Prompt cache went cold · next turn may resend ~{} tok · /cache extends",
                token_label
            ),
            ColdCacheWarningTrigger::RequestStart => format!(
                "🧊 Prompt cache went cold {} ago · this request may resend ~{} tok",
                crate::tui::format_compact_age(expired_ago_secs),
                token_label
            ),
        };
        self.push_display_message(DisplayMessage::system(message));
        true
    }
}
