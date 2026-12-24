// Purpose: Hydrate and maintain the provider transcript, compact history and report resulting usage.
// Invariants: Reseed compaction on replacement and invalidate stale cache and context estimates after compaction.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/compaction_notice_tests.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/startup_notice.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/tests.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands_compact.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve.rs
// ├── crates/jcode-tui/src/tui/app/commands_manual_subagent.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/compaction_notice_tests.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/tests.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_context_report.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_picker_startup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/account_acknowledgements.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/serverless_live_identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/paste_ownership_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/status_notice.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/client_diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/terminal_setup_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections.rs
// ├── crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections/attempt_retries.rs
// ├── crates/jcode-tui/src/tui/app/tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_activity.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// ├── crates/jcode-tui/src/tui/app/turn_system_reminder.rs
// └── crates/jcode-tui/src/tui/app/turn_usage_tests/accepted_prompts.rs
mod features;
mod notices;
mod recovery;
mod startup_notice;
use super::*;

impl App {
    pub(super) fn ensure_provider_messages_hydrated(&mut self) {
        if !self.is_remote || !self.messages.is_empty() || self.session.messages.is_empty() {
            return;
        }

        let provider_messages = self.session.messages_for_provider_uncached();
        self.replace_provider_messages(provider_messages);
    }

    pub(super) fn materialized_provider_messages(&self) -> Vec<Message> {
        if self.is_remote || !self.messages.is_empty() {
            self.messages.clone()
        } else {
            self.session.messages_for_provider_uncached()
        }
    }

    pub(super) fn local_transcript_message_count(&self) -> usize {
        if self.is_remote {
            self.messages.len()
        } else {
            self.session.messages.len()
        }
    }

    pub(super) fn format_compaction_strategy_label(trigger: &str) -> &'static str {
        match trigger {
            "manual" => "manual",
            "proactive" => "proactive",
            "semantic" => "semantic",
            "reactive" => "reactive",
            "auto_recovery" => "automatic recovery",
            "hard_compact" => "emergency",
            _ => "automatic",
        }
    }

    pub(super) fn format_compaction_started_message(trigger: &str) -> String {
        let strategy = Self::format_compaction_strategy_label(trigger);
        format!("📦 Compacting context ({strategy})")
    }

    pub(super) fn format_compaction_progress_notice(elapsed: std::time::Duration) -> String {
        const BAR_WIDTH: usize = 12;
        const PULSE_WIDTH: usize = 4;
        let max_start = BAR_WIDTH.saturating_sub(PULSE_WIDTH);
        let frame = (elapsed.as_millis() / 180) as usize;
        let period = (max_start * 2).max(1);
        let phase = frame % period;
        let start = if phase <= max_start {
            phase
        } else {
            period - phase
        };
        let mut bar = String::with_capacity(BAR_WIDTH);
        for idx in 0..BAR_WIDTH {
            if (start..start + PULSE_WIDTH).contains(&idx) {
                bar.push('█');
            } else {
                bar.push('░');
            }
        }
        format!("Compacting context [{}] {:.0}s", bar, elapsed.as_secs_f32())
    }

    pub(super) fn format_compaction_complete_message(
        event: &crate::compaction::CompactionEvent,
        context_limit: u64,
    ) -> String {
        if event.trigger == "hard_compact" {
            return Self::format_emergency_compaction_message(event, context_limit);
        }

        let strategy = Self::format_compaction_strategy_label(&event.trigger);
        Self::format_compaction_usage_message(event, context_limit, strategy)
    }

    pub(super) fn format_emergency_compaction_message(
        event: &crate::compaction::CompactionEvent,
        context_limit: u64,
    ) -> String {
        Self::format_compaction_usage_message(event, context_limit, "emergency")
    }

    fn format_compaction_usage_message(
        event: &crate::compaction::CompactionEvent,
        context_limit: u64,
        strategy: &str,
    ) -> String {
        let usage = |tokens: u64| {
            if context_limit > 0 {
                format!(
                    "~{} tokens ({:.1}%)",
                    Self::format_compaction_number(tokens),
                    tokens as f64 / context_limit as f64 * 100.0,
                )
            } else {
                format!("~{} tokens", Self::format_compaction_number(tokens))
            }
        };
        // Show whatever is known. Never print "unavailable": a missing side is
        // simply omitted, and with no counts at all the message count is used.
        match (event.pre_tokens, event.post_tokens) {
            (Some(pre), Some(post)) => {
                format!(
                    "📦 Compacted ({strategy}): {} → {}",
                    usage(pre),
                    usage(post)
                )
            }
            (Some(pre), None) => format!("📦 Compacted ({strategy}): from {}", usage(pre)),
            (None, Some(post)) => format!("📦 Compacted ({strategy}): now {}", usage(post)),
            (None, None) => match event.messages_compacted.filter(|count| *count > 0) {
                Some(count) => format!(
                    "📦 Compacted ({strategy}): {} older message{} summarized",
                    Self::format_compaction_number(count as u64),
                    if count == 1 { "" } else { "s" },
                ),
                None => match event.messages_dropped.filter(|count| *count > 0) {
                    Some(count) => format!(
                        "📦 Compacted ({strategy}): {} message{} dropped",
                        Self::format_compaction_number(count as u64),
                        if count == 1 { "" } else { "s" }
                    ),
                    None => format!("📦 Compacted ({strategy})"),
                },
            },
        }
    }

    pub(super) fn format_compaction_number(value: u64) -> String {
        let digits = value.to_string();
        let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
        for (idx, ch) in digits.chars().rev().enumerate() {
            if idx > 0 && idx % 3 == 0 {
                formatted.push(',');
            }
            formatted.push(ch);
        }
        formatted.chars().rev().collect()
    }

    pub(super) fn add_provider_message(&mut self, message: Message) {
        if self.is_remote {
            self.ensure_provider_messages_hydrated();
            self.messages.push(message.clone());
        }
        if self.is_remote || !self.provider.uses_jcode_compaction() {
            return;
        }
        let compaction = self.registry.compaction();
        if let Ok(mut manager) = compaction.try_write() {
            manager.notify_message_added_with(&message);
        };
    }

    pub(super) fn replace_provider_messages(&mut self, messages: Vec<Message>) {
        self.messages = messages;
        self.last_injected_memory_signature = None;
        self.reset_tool_output_tracking();
        self.reseed_compaction_from_provider_messages();
        self.note_runtime_memory_event_force("provider_messages_replaced", "provider_view_reset");
    }

    pub(super) fn clear_provider_messages(&mut self) {
        self.messages.clear();
        self.last_injected_memory_signature = None;
        self.reset_tool_output_tracking();
        self.reseed_compaction_from_provider_messages();
        self.note_runtime_memory_event_force("provider_messages_cleared", "provider_view_cleared");
    }

    pub(super) fn reset_tool_output_tracking(&mut self) {
        self.tool_call_ids.clear();
        self.tool_result_ids.clear();
        self.tool_output_scan_index = 0;
    }

    pub(super) fn reseed_compaction_from_provider_messages(&mut self) {
        if self.is_remote
            || (!self.provider.uses_jcode_compaction() && self.session.compaction.is_none())
        {
            return;
        }
        let provider_messages = self.materialized_provider_messages();
        let context_budget = self.context_limit as usize;
        let compaction = self.registry.compaction();
        if let Ok(mut manager) = compaction.try_write() {
            manager.reset();
            manager.set_budget_for_provider(context_budget, self.provider.name());
            if let Some(state) = self.session.compaction.as_ref() {
                manager.restore_persisted_state_with(state, &provider_messages);
            } else {
                manager.seed_restored_messages_with(&provider_messages);
            }
            if manager.discard_oversized_openai_native_compaction() {
                self.sync_session_compaction_state_from_manager(&manager);
            }
        };
    }

    pub(super) fn sync_session_compaction_state_from_manager(
        &mut self,
        manager: &crate::compaction::CompactionManager,
    ) {
        if !manager.persisted_state_matches(self.session.compaction.as_deref()) {
            self.session.compaction = manager.persisted_state().map(Arc::new);
            if let Err(err) = self.session.save() {
                crate::logging::error(&format!(
                    "Failed to persist compaction state for session {}: {}",
                    self.session.id, err
                ));
            }
        }
    }

    pub(super) fn apply_openai_native_compaction(
        &mut self,
        encrypted_content: String,
        compacted_count: usize,
    ) -> anyhow::Result<()> {
        let encrypted_content_len = encrypted_content.len();
        let (summary_text, openai_encrypted_content) =
            if crate::provider::openai_request::openai_encrypted_content_is_sendable(
                &encrypted_content,
            ) {
                (String::new(), Some(encrypted_content))
            } else {
                crate::logging::warn(&format!(
                    "Discarding oversized OpenAI native compaction payload before TUI persist ({} chars)",
                    encrypted_content_len,
                ));
                (
                    crate::provider::openai_request::openai_encrypted_content_fallback_summary(
                        encrypted_content_len,
                    ),
                    None,
                )
            };
        let state = crate::session::StoredCompactionState {
            summary_text,
            openai_encrypted_content: openai_encrypted_content.map(Into::into),
            covers_up_to_turn: compacted_count,
            original_turn_count: compacted_count,
            compacted_count,
        };

        self.session.compaction = Some(Arc::new(state.clone()));
        let provider_messages = self.materialized_provider_messages();
        let context_budget = self.context_limit as usize;
        let compaction = self.registry.compaction();
        if let Ok(mut manager) = compaction.try_write() {
            manager.set_budget_for_provider(context_budget, self.provider.name());
            manager.restore_persisted_state_with(&state, &provider_messages);
        }

        self.invalidate_kv_cache_after_compaction();
        self.session.save()?;
        Ok(())
    }

    pub(super) fn messages_for_provider(&mut self) -> (Vec<Message>, Option<CompactionEvent>) {
        self.ensure_provider_messages_hydrated();

        if self.is_remote {
            return (self.messages.clone(), None);
        }
        let mut base_messages = self.materialized_provider_messages();
        if !self.provider.supports_compaction() && self.session.compaction.is_none() {
            crate::compaction::compact_request_images(&mut base_messages);
            return (base_messages, None);
        }
        let compaction = self.registry.compaction();
        match compaction.try_write() {
            Ok(mut manager) => {
                let discarded_oversized_native =
                    manager.discard_oversized_openai_native_compaction();
                if self.provider.uses_jcode_compaction() {
                    let action = manager.ensure_context_fits(&base_messages, self.provider.clone());
                    match action {
                        crate::compaction::CompactionAction::BackgroundStarted { trigger } => {
                            self.push_display_message(DisplayMessage::system(
                                Self::format_compaction_started_message(&trigger),
                            ));
                            self.set_status_notice("Compacting context");
                        }
                        crate::compaction::CompactionAction::HardCompacted(_) => {}
                        crate::compaction::CompactionAction::None => {}
                    }
                }
                let messages = manager.messages_for_api_with(&base_messages);
                let event = manager.take_compaction_event();
                if event.is_some() || discarded_oversized_native {
                    self.sync_session_compaction_state_from_manager(&manager);
                }
                (messages, event)
            }
            Err(_) => {
                crate::compaction::compact_request_images(&mut base_messages);
                (base_messages, None)
            }
        }
    }

    pub(super) fn poll_compaction_completion(&mut self) -> bool {
        if self.is_remote
            || (!self.provider.supports_compaction() && self.session.compaction.is_none())
        {
            return false;
        }
        let provider_messages = self.materialized_provider_messages();
        let compaction = self.registry.compaction();
        if let Ok(mut manager) = compaction.try_write()
            && let Some(event) = manager.poll_compaction_event_with(&provider_messages)
        {
            self.sync_session_compaction_state_from_manager(&manager);
            self.handle_compaction_event(event);
            return true;
        }
        false
    }

    pub(super) fn handle_compaction_event(&mut self, event: CompactionEvent) {
        self.commit_pending_streaming_assistant_message();
        self.invalidate_kv_cache_after_compaction();
        // Remote clients hold a transcript-stripped stub; the server owns the
        // session file and already persisted the compaction.
        if !self.is_remote
            && let Err(err) = self.session.save()
        {
            crate::logging::warn(&format!(
                "Failed to persist provider session reset after compaction for session {}: {}",
                self.session.id, err
            ));
        }
        let message = if event.messages_dropped.is_some() {
            self.set_status_notice("Emergency compaction");
            Self::format_emergency_compaction_message(&event, self.context_limit)
        } else {
            self.set_status_notice("Context compacted");
            Self::format_compaction_complete_message(&event, self.context_limit)
        };
        self.push_display_message(DisplayMessage::system(message));
    }

    pub(super) fn invalidate_kv_cache_after_compaction(&mut self) {
        // Compaction intentionally replaces the provider-facing transcript
        // (typically hundreds of messages become summary + recent tail). The
        // previous request is therefore not a valid append-only cache baseline.
        // Advance the generation as well as clearing the current baseline so a
        // pre-compaction request that completes later cannot restore stale state.
        self.kv_cache.cache_generation = self.kv_cache.cache_generation.wrapping_add(1);
        self.cost.remote_call.prompt_invalidated = true;
        self.retire_cache_baseline();
        self.last_turn_input_tokens = None;
        if !self.is_remote && !self.is_replay {
            crate::session_telemetry::clear_context(&self.session.id);
        }
        self.kv_cache.kv_cache_tail.reset();
        self.kv_cache.cold_cache_warned_baseline_completed_at = None;
        self.provider_session_id = None;
        self.session.provider_session_id = None;
        self.context_warning_shown = false;
        // The sidebar/status context figure is derived from the last
        // provider-reported stream usage, which described the *pre-compaction*
        // message list. Mark it stale so the display falls back to the local
        // estimate over the new (summary + recent) active messages until the
        // next provider usage report arrives (issue #441). The raw counters
        // are kept intact for turn footers and cost accounting.
        self.streaming.streaming_context_stale = true;
        self.streaming.streaming_usage_call_reset_pending = true;
        self.bump_context_revision();
    }
}

#[cfg(test)]
#[path = "compaction_notice_tests.rs"]
mod compaction_notice_tests;

#[cfg(test)]
mod tests;
