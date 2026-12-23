// Purpose: Restore retained drafts or consumed failover input after terminal failures.
// Invariants: Prefer the complete draft and avoid overwriting newer composer text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/model_context_failover_notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_retry_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_terminal_retry_tests.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn restore_failover_payload(
        &mut self,
        payload: super::super::FallbackResendPayload,
    ) {
        // Both a denied ModelChanged and a route request Error restore the
        // held payload. Keep the actionable error, not a promise to retry.
        if self.is_serverless_session() && !self.automatic_failover_targets.is_empty() {
            self.remove_failover_switching_message();
        }
        self.log_recovery_event(
            crate::logging::LogLevel::Info,
            "RECOVERY_DRAFT_RESTORE",
            "held_payload",
        );
        let restored = payload.raw_input.unwrap_or(payload.content);
        let into_empty_composer = self.input.is_empty();
        if into_empty_composer {
            self.input = restored;
        } else if !restored.is_empty() && self.input != restored {
            // Do not turn a partially typed command or prompt into a different
            // request. Keep the held request recoverable in the transcript.
            self.push_display_message(DisplayMessage::system(format!(
                "Failover request was not resent. Your draft text is preserved. Recover the previous request from here:\n\n{restored}"
            )));
        }
        for image in payload.images {
            if !self.pending_images.contains(&image) {
                self.pending_images.push(image);
            }
        }
        self.ensure_input_image_markers();
        if into_empty_composer {
            // After any appended attachment markers.
            self.cursor_pos = self.input.len();
        }
    }

    /// Recover the complete user payload before a terminal retry path clears it.
    /// Restoring only `last_submitted_input` loses consumed image attachments.
    pub(in crate::tui::app) fn restore_terminal_remote_retry_input(&mut self) {
        if self.restore_retained_remote_draft() {
            self.rate_limit_pending_message = None;
            self.last_submitted_input = None;
            return;
        }
        self.log_recovery_event(
            crate::logging::LogLevel::Warn,
            "RECOVERY_RETRY_RESTORE",
            "terminal_retry_stop",
        );
        if let Some(pending) = self
            .rate_limit_pending_message
            .take_if(|pending| !pending.is_system)
        {
            let raw_input = self.last_submitted_input.take();
            self.restore_failover_payload(super::super::FallbackResendPayload {
                content: pending.content,
                images: pending.images,
                is_system: pending.is_system,
                system_reminder: pending.system_reminder,
                auto_retry: pending.auto_retry,
                retry_attempts: pending.retry_attempts,
                raw_input,
            });
            self.reset_tab_completion();
            crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(self);
        } else {
            self.restore_failed_input_to_box();
        }
    }

    /// Put the prompt that started the failed turn back into the input box so the
    /// user does not lose what they typed when a turn errors out (for example a
    /// "token refresh needed" / auth error). Only restores when the input box is
    /// empty, so we never clobber text the user has already started typing.
    pub(in crate::tui::app) fn restore_failed_input_to_box(&mut self) {
        if self.restore_retained_remote_draft() {
            self.last_submitted_input = None;
            return;
        }
        let Some(prompt) = self.last_submitted_input.take() else {
            return;
        };
        if prompt.trim().is_empty() {
            return;
        }
        if !self.input.is_empty() {
            // User already started a new prompt; do not overwrite it.
            return;
        }
        self.restored_failed_input = Some(prompt.clone());
        self.input = prompt;
        self.cursor_pos = self.input.len();
        self.reset_tab_completion();
        crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(self);
        self.set_status_notice("Prompt restored to input after error");
    }
}
