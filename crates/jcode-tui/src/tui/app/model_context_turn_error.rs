// Purpose: Classify failed turns, recover context limits and offer route or usage recovery.
// Invariants: Preserve edited input and stop automatic follow-ups for non-retryable failures.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
// └── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
use super::*;

impl App {
    /// The server resumed the turn whose prompt was restored after an error
    /// (e.g. reconnect + "resuming interrupted work"). Withdraw the restored
    /// copy if the user has not edited it, so it is not sent twice.
    pub(in crate::tui::app) fn withdraw_restored_failed_input_on_resume(&mut self) {
        let Some(restored) = self.restored_failed_input.take() else {
            return;
        };
        if self.input == restored {
            self.last_submitted_input = Some(restored);
            self.input.clear();
            self.cursor_pos = 0;
            self.reset_tab_completion();
            self.sync_model_picker_preview_from_input();
        }
    }

    /// Attach router chrome to the originating notice only, not to every
    /// subsequent retry/fallback message that mentions the same failure.
    pub(in crate::tui::app) fn push_turn_notice(
        &mut self,
        mut notice: DisplayMessage,
        cause: &str,
    ) {
        if (crate::provider::error_looks_like_credential_failure(cause)
            || jcode_provider_core::is_definitive_usage_exhaustion(cause)
            || cause.contains("selected account is missing from the cloud vault")
            || cause.to_ascii_lowercase().contains("rate limit"))
            && !self
                .display_messages()
                .iter()
                .rev()
                .take_while(|m| m.role != "user")
                .any(|m| m.role != "account_router" && m.title.as_deref() == Some("Account router"))
        {
            notice.title = Some("Account router".into());
        }
        self.push_display_message(notice);
    }

    pub(in crate::tui::app) fn handle_turn_error(&mut self, error: impl Into<String>) {
        let error = error.into();
        self.last_stream_error = Some(error.clone());
        if let Some(stop) = crate::network_retry::hosted_turn_stop(&error) {
            self.push_display_message(DisplayMessage::error(Self::compact_provider_failure(
                &error,
            )));
            self.stop_hosted_resend(Some(stop), &error);
            return;
        }
        self.refresh_openai_usage_after_quota_error(&error);
        if error.starts_with(crate::agent::Agent::MALFORMED_TOOL_CALL_ERROR_PREFIX) {
            // The agent already used its schema-guided recovery attempts.
            // Auto-poke must not start a new turn and reset that circuit breaker.
            super::super::commands::disable_auto_poke(self);
            self.overnight_auto_poke = None;
            self.clear_pending_remote_retry();
            self.restore_failed_input_to_box();
            self.push_display_message(DisplayMessage::error(error));
            self.set_status_notice("Paused: invalid tool arguments");
            return;
        }

        // A usage limit with a known reset is a pause: hold the turn and run
        // it again after the reset (local mode).
        if self.hold_local_turn_for_usage_limit(&error) {
            return;
        }

        if let Some(prompt) = crate::provider::parse_failover_prompt_message(&error) {
            self.handle_provider_failover_prompt(prompt);
            self.restore_failed_input_to_box();
            return;
        }
        self.restore_failed_input_to_box();

        let visible_error = Self::compact_provider_failure(&error);
        if is_request_payload_too_large_error(&error) {
            // 413 is a request body-size rejection driven by inline images.
            // Strip oversized images now so a manual resubmit (or auto-poke
            // retry) goes through, and keep auto-poke alive.
            let stripped = self
                .session
                .strip_oversized_images(crate::compaction::PAYLOAD_IMAGE_CHAR_BUDGET);
            if stripped > 0 {
                self.messages.clear();
                self.reseed_compaction_from_provider_messages();
                self.push_display_message(DisplayMessage::error(format!(
                    "Error: {} Dropped {} oversized image(s); you can retry.",
                    visible_error, stripped
                )));
            } else {
                self.push_display_message(DisplayMessage::error(format!(
                    "Error: {} Request body was too large but no inline images could be dropped. Run /fix to try manual recovery.",
                    visible_error
                )));
                super::super::commands::stop_auto_poke_for_non_retryable_error(self, &error);
                self.stop_overnight_auto_poke_for_non_retryable_error(&error);
            }
            return;
        }

        if is_context_limit_error(&error) {
            let recovery = self.auto_recover_context_limit();
            let should_stop_auto_poke = recovery.is_none();
            let hint = match recovery {
                Some(msg) => format!(" {}", msg),
                None => " Context limit exceeded but auto-recovery failed. Run /fix to try manual recovery.".to_string(),
            };
            self.push_display_message(DisplayMessage::error(format!(
                "Error: {}{}",
                visible_error, hint
            )));
            if should_stop_auto_poke {
                super::super::commands::stop_auto_poke_for_non_retryable_error(self, &error);
                self.stop_overnight_auto_poke_for_non_retryable_error(&error);
            }
        } else {
            // Offer a one-keypress switch to the next best model/auth-method
            // (e.g. broken API key -> working OAuth login) before giving up. The
            // offer is informational; auto-poke still stops so an unattended loop
            // does not silently keep retrying a path that needs a human decision.
            let offered = self.offer_fallback_after_error(&error);
            if offered && self.pending_provider_failover.is_some() {
                // The countdown notice already includes the compact cause.
            } else if offered {
                self.push_turn_notice(
                    DisplayMessage::error(format!("Error: {}", visible_error)),
                    &error,
                );
            } else {
                self.push_turn_notice(
                    DisplayMessage::error(format!(
                        "Error: {} Run /fix to attempt recovery.",
                        visible_error
                    )),
                    &error,
                );
            }
            super::super::commands::stop_auto_poke_for_non_retryable_error(self, &error);
            self.stop_overnight_auto_poke_for_non_retryable_error(&error);
        }
    }

    pub(in crate::tui::app) fn auto_recover_context_limit(&mut self) -> Option<String> {
        if self.is_remote || !self.provider.supports_compaction() {
            return None;
        }
        let compaction = self.registry.compaction();
        let mut manager = compaction.try_write().ok()?;
        let mut provider_messages = self.materialized_provider_messages();

        let usage = manager.context_usage_with(&provider_messages);
        if usage > 1.5 {
            let recovery = manager.recover_within_budget(&mut provider_messages);
            if recovery.did_anything() {
                self.messages = provider_messages.clone();
                self.invalidate_kv_cache_after_compaction();
                self.sync_session_compaction_state_from_manager(&manager);
                return Some(format!(
                    "{} You can continue.",
                    recovery.summary_line(usage)
                ));
            }
        }

        if let Some(observed_tokens) = self.current_stream_context_tokens() {
            manager.update_observed_input_tokens(observed_tokens);
        }

        match manager.force_compact_with(&provider_messages, self.provider.clone()) {
            Ok(()) => Some(
                "⚡ Auto-compaction started - summarizing old messages in background. Retry in a moment."
                    .to_string(),
            ),
            Err(reason) => {
                crate::logging::error(&format!(
                    "[auto_recover] force_compact failed: {}",
                    reason
                ));
                match manager.hard_compact_with(&provider_messages) {
                    Ok(dropped) => {
                        self.invalidate_kv_cache_after_compaction();
                        self.sync_session_compaction_state_from_manager(&manager);
                        Some(format!(
                            "⚡ Emergency compaction: dropped {} old messages. You can continue.",
                            dropped
                        ))
                    }
                    Err(_) => {
                        let truncated = manager.emergency_truncate_with(&mut provider_messages);
                        if truncated > 0 {
                            self.messages = provider_messages;
                            self.invalidate_kv_cache_after_compaction();
                            Some(format!(
                                "⚡ Emergency truncation: shortened {} large tool result(s) to fit context. You can continue.",
                                truncated
                            ))
                        } else {
                            None
                        }
                    }
                }
            }
        }
    }
}
