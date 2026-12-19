// Purpose: Repair broken tool history for /fix and settle model refresh notifications.
// Invariants: Keep refresh results scoped to the session and report compaction failures to the user.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/model_context_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// └── crates/jcode-tui/src/tui/status_rows.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// └── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// Purpose: Keep model context helpers in bounded source units.
impl App {

    pub(super) fn run_fix_command(&mut self) {
        let mut actions: Vec<String> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let last_error = self.last_stream_error.clone();
        let context_error = last_error
            .as_deref()
            .map(is_context_limit_error)
            .unwrap_or(false);

        let repaired = self.repair_missing_tool_outputs();
        if repaired > 0 {
            actions.push(format!("Recovered {} missing tool output(s).", repaired));
        }

        if self.summarize_tool_results_missing().is_some() {
            self.recover_session_without_tools();
            actions.push("Created a recovery session with text-only history.".to_string());
        }

        if self.provider_session_id.is_some() || self.session.provider_session_id.is_some() {
            self.provider_session_id = None;
            self.session.provider_session_id = None;
            actions.push("Reset provider session resume state.".to_string());
        }

        if !self.is_remote && self.provider.supports_compaction() {
            let observed_tokens = self
                .current_stream_context_tokens()
                .or_else(|| context_error.then_some(self.context_limit));
            let compaction = self.registry.compaction();
            match compaction.try_write() {
                Ok(mut manager) => {
                    let mut provider_messages = self.materialized_provider_messages();
                    if let Some(tokens) = observed_tokens {
                        manager.update_observed_input_tokens(tokens);
                    }
                    let usage = manager.context_usage_with(&provider_messages);
                    if usage > 1.5 {
                        let recovery = manager.recover_within_budget(&mut provider_messages);
                        match recovery.dropped {
                            Some(dropped) if dropped > 0 => {
                                self.sync_session_compaction_state_from_manager(&manager);
                                actions.push(format!(
                                    "Emergency compaction: dropped {} old messages (context was at {:.0}%).",
                                    dropped,
                                    usage * 100.0
                                ));
                            }
                            Some(_) => {}
                            None => {
                                notes.push("Hard compaction failed.".to_string());
                            }
                        }
                        if recovery.truncated > 0 {
                            self.messages = provider_messages.clone();
                            actions.push(format!(
                                "Emergency truncation: shortened {} large tool result(s) to fit context.",
                                recovery.truncated
                            ));
                        }
                    } else {
                        match manager.force_compact_with(&provider_messages, self.provider.clone())
                        {
                            Ok(()) => {
                                actions.push("Started background context compaction.".to_string())
                            }
                            Err(reason) => match manager.hard_compact_with(&provider_messages) {
                                Ok(dropped) => {
                                    self.sync_session_compaction_state_from_manager(&manager);
                                    actions.push(format!(
                                            "Emergency compaction: dropped {} old messages (normal compaction failed: {}).",
                                            dropped, reason
                                        ));
                                }
                                Err(hard_reason) => {
                                    notes.push(format!(
                                        "Compaction not started: {}. Emergency fallback: {}",
                                        reason, hard_reason
                                    ));
                                }
                            },
                        }
                    }
                }
                Err(_) => notes.push("Could not access compaction manager (busy).".to_string()),
            };
        } else {
            notes.push("Compaction is unavailable for this provider.".to_string());
        }

        self.context_warning_shown = false;
        self.last_stream_error = None;
        self.set_status_notice("Fix applied");

        let mut content = String::from("Fix Results:\n");
        if actions.is_empty() {
            content.push_str("• No structural issues detected.\n");
        } else {
            for action in &actions {
                content.push_str(&format!("• {}\n", action));
            }
        }
        for note in &notes {
            content.push_str(&format!("• {}\n", note));
        }
        if let Some(last_error) = &last_error {
            content.push_str(&format!(
                "\nLast error: {}",
                crate::util::truncate_str(last_error, 200)
            ));
        }
        self.push_display_message(DisplayMessage::system(content));
    }
}
impl App {
    pub(super) fn handle_model_refresh_completed(
        &mut self,
        completed: crate::bus::ModelRefreshCompleted,
    ) {
        let completion_matches_active =
            self.active_client_session_id() == Some(completed.session_id.as_str());
        let completion_matches_local = completed.session_id == self.session.id;
        if !completion_matches_active && !completion_matches_local {
            return;
        }
        match completed.result {
            Ok(summary) => {
                self.invalidate_model_picker_cache();
                self.finish_background_task(
                    "refresh-model-list".to_string(),
                    "Model list refresh".to_string(),
                    crate::tui::BackgroundTaskRowStatus::Completed,
                );
                self.push_display_message(DisplayMessage::system(format_model_refresh_summary(
                    &summary,
                )));
                self.set_status_notice(format!(
                    "Model list refreshed: +{} models, +{} routes, ~{} changed",
                    summary.models_added, summary.routes_added, summary.routes_changed
                ));
            }
            Err(error) => {
                self.finish_background_task(
                    "refresh-model-list".to_string(),
                    "Model list refresh".to_string(),
                    crate::tui::BackgroundTaskRowStatus::Failed,
                );
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to refresh model list: {}",
                    error
                )));
                self.set_status_notice("Model list refresh failed");
            }
        }
    }
}
