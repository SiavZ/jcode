// Purpose: Capture model, account, retention policy and prompt fingerprints before a provider call.
// Invariants: Advance call indexes within a turn and mark a new usage boundary before recording the request.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/provider/cache_retention.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// └── crates/jcode-tui/src/tui/app_helpers_01.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_attribution.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_retention_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/final_response_followup.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-tui/src/tui/app/tests/retained_cache_warning_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/streaming_rate.rs
// ├── crates/jcode-tui/src/tui/app/tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn_usage_tests.rs
// └── crates/jcode-tui/src/tui/app/turn_usage_tests/accepted_prompts.rs
use super::*;

impl PendingKvCacheRequest {
    pub(super) fn wire(&self) -> crate::kv_cache_monitor::WireDiagnostics {
        self.signature
            .as_ref()
            .map_or_else(crate::kv_cache_monitor::WireDiagnostics::default, |s| {
                s.wire.diagnostics
            })
    }
}

impl App {
    // Only a request-scoped signal counts. The status bar's last connection
    // survives call boundaries and may belong to a different route or turn.
    pub(super) fn note_cache_connection(
        &mut self,
        connection: &str,
        cache: Option<crate::kv_cache_monitor::CacheEvidence>,
    ) {
        if let Some(signature) = self
            .kv_cache
            .pending_kv_cache_request
            .as_mut()
            .and_then(|r| r.signature.as_mut())
        {
            if let Some(cache) = cache {
                signature.wire.diagnostics.evidence = cache;
            }
            signature.wire.diagnostics.connection(connection);
        }
    }

    pub(super) fn begin_kv_cache_request(
        &mut self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system_static: &str,
        system_dynamic: &str,
    ) {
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
        let signature =
            Self::kv_cache_request_signature(messages, tools, system_static, system_dynamic);
        let baseline_messages_prefix_matches = baseline
            .as_ref()
            .and_then(|baseline| baseline.signature.as_ref())
            .map(|previous| Self::kv_cache_signatures_prefix_match(&signature, previous));

        self.maybe_push_cold_cache_warning(
            turn_number,
            self.kv_cache.kv_cache_turn_call_index,
            baseline.as_ref(),
        );
        self.pause_streaming_tps(false);
        self.mark_stream_usage_call_boundary();

        self.kv_cache.pending_kv_cache_request = Some(PendingKvCacheRequest {
            started_at: Some(Instant::now()),
            utc_day: crate::kv_cache_monitor::utc_day_now(),
            turn_number,
            call_index: self.kv_cache.kv_cache_turn_call_index,
            cache_ttl_secs: crate::tui::cache_ttl_for_provider_model(
                &self.kv_cache_provider_name(),
                Some(&self.kv_cache_provider_model()),
            ),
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

    pub(super) fn kv_cache_request_signature(
        messages: &[Message],
        tools: &[ToolDefinition],
        system_static: &str,
        system_dynamic: &str,
    ) -> KvCacheRequestSignature {
        let dynamic_trimmed = system_dynamic.trim();
        // The dynamic block precedes the transcript, so it is part of the
        // cached prefix. Hash it with the static block so a change is
        // attributed to the harness rather than reported as a plain low read.
        let system_hash = if dynamic_trimmed.is_empty() {
            stable_hash_str(system_static)
        } else {
            stable_hash_str(&format!("{system_static}\n\n{dynamic_trimmed}"))
        };
        KvCacheRequestSignature {
            wire: Default::default(),
            system_static_hash: system_hash,
            tools_hash: stable_hash_json(tools),
            messages_hash: stable_hash_json(&cache_relevant_messages(messages)),
            message_hashes: message_hashes(messages),
            message_count: messages.len(),
            tool_count: tools.len(),
            system_static_chars: system_static.chars().count(),
            tools_json_chars: stable_json_len(tools),
            messages_json_chars: stable_json_len(messages),
            ephemeral_hash: if dynamic_trimmed.is_empty() {
                None
            } else {
                Some(stable_hash_str(dynamic_trimmed))
            },
            ephemeral_chars: dynamic_trimmed.chars().count(),
            ephemeral_message_count: usize::from(!dynamic_trimmed.is_empty()),
        }
    }
}
