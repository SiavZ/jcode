// Purpose: Coordinate checkpoint selection, remote list and restore replies and composer restoration.
// Invariants: Correlate requests by session and ID and require the matching history for a conversation restore.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/rewind.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/rewind/drafts.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/rewind/state.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── crates/jcode-tui/src/tui/dialog.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/rewind.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
//! Checkpoint rewind UI state shared by the local and wire clients.
use super::*;
use crate::protocol::{RewindCheckpoint, RewindMode, RewindResult, RewindTargetKind, ServerEvent};
use crate::tui::backend::{RemoteConnection, RemoteEventState};
use crate::tui::dialog::Dialog;

mod drafts;
mod local;
mod state;
pub(super) use state::RewindUiState;

impl App {
    pub(super) fn conversation_rewind_history_pending(&self, session_id: &str) -> bool {
        self.checkpoint_conversation_restore_pending(session_id)
            || self.pending_remote_rewind_notice.is_some()
    }

    pub(super) fn checkpoint_conversation_restore_pending(&self, session_id: &str) -> bool {
        self.rewind_ui.replaced_session.as_deref() == Some(session_id)
            || self
                .rewind_ui
                .restore_request
                .as_ref()
                .is_some_and(|(_, session, mode)| {
                    mode.restores_conversation() && session == session_id
                })
    }

    pub(super) fn finish_legacy_rewind_notice(&mut self) {
        if let Some(notice) = self.pending_remote_rewind_notice.take() {
            let content = if notice.undo {
                "✓ Undid rewind. Restored the messages removed by the last rewind.".to_string()
            } else {
                format!(
                    "✓ Rewound to message {}. Removed {} message{}. Undo anytime with /rewind undo.",
                    notice.message_index.unwrap_or_default(),
                    notice.changed_messages,
                    if notice.changed_messages == 1 {
                        ""
                    } else {
                        "s"
                    }
                )
            };
            self.push_display_message(DisplayMessage::system(content));
        }
    }

    /// Whether this History answers the pending conversation restore.
    pub(super) fn is_checkpoint_history(&self, id: u64, session_id: &str) -> bool {
        self.rewind_ui.replaced_session.as_deref() == Some(session_id)
            || self
                .rewind_ui
                .restore_request
                .as_ref()
                .is_some_and(|(request, session, mode)| {
                    *request == id && session == session_id && mode.restores_conversation()
                })
    }

    pub(super) fn invalidate_rewind_ui(&mut self) {
        if self.rewind_ui.restore_request.is_some() {
            // The host may have committed the restore. Keep queued work as
            // drafts instead of replaying it onto an unknown conversation.
            self.clear_rewind_continuation_state();
            self.set_status_notice(
                "Checkpoint restore outcome is unknown; inspect the session before retrying",
            );
        }
        self.rewind_ui = RewindUiState {
            local_provider_reset_pending: self.rewind_ui.local_provider_reset_pending,
            ..Default::default()
        };
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.is_rewind())
        {
            self.dialog = None;
        }
    }
    pub(super) fn bind_local_rewind_checkpoint(&mut self, checkpoint_id: Option<String>) {
        let Some(checkpoint_id) = checkpoint_id else {
            return;
        };
        let Some(message_id) = self
            .session
            .messages
            .last()
            .map(|message| message.id.clone())
        else {
            return;
        };
        if let Err(error) = self
            .session
            .bind_rewind_checkpoint(&checkpoint_id, &message_id)
        {
            self.push_display_message(DisplayMessage::error(format!(
                "Could not bind rewind checkpoint: {error}"
            )));
        }
    }
    /// Called only after modal/selection/cancellation handling has declined the key.
    pub(super) fn rewind_empty_escape(&mut self, previous: Option<Instant>, now: Instant) -> bool {
        if self.is_processing || !self.input.is_empty() || !self.pending_images.is_empty() {
            return false;
        }
        if previous
            .is_some_and(|at| now.saturating_duration_since(at) <= Duration::from_millis(500))
        {
            self.rewind_ui.last_empty_escape = None;
            true
        } else {
            self.rewind_ui.last_empty_escape = Some(now);
            self.set_status_notice("Press Esc again to rewind");
            false
        }
    }

    pub(super) fn open_rewind_dialog_local(&mut self) {
        self.rewind_ui.last_empty_escape = None;
        self.dialog = Some(Dialog::rewind_loading());
        if self.is_remote {
            self.rewind_dialog_error("Reconnect to the server to load checkpoints.".to_string());
            return;
        }
        match self.session.rewind_checkpoints() {
            Ok(checkpoints) => self.apply_rewind_checkpoints(checkpoints),
            Err(error) => self.rewind_dialog_error(error),
        }
    }

    pub(super) fn apply_rewind_checkpoints(&mut self, checkpoints: Vec<RewindCheckpoint>) {
        if let Some(dialog) = self.dialog.as_mut().filter(|dialog| dialog.is_rewind()) {
            dialog.set_rewind_checkpoints(checkpoints);
        }
    }

    pub(super) fn rewind_dialog_error(&mut self, error: String) {
        if let Some(dialog) = self.dialog.as_mut().filter(|dialog| dialog.is_rewind()) {
            dialog.pending_rewind = false;
            dialog.set_status(Some(error));
        } else {
            self.set_status_notice(error);
        }
    }

    pub(super) fn finish_checkpoint_rewind(&mut self, result: RewindResult) {
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.is_rewind())
        {
            self.dialog = None;
        }
        self.rewind_ui.last_empty_escape = None;
        if result.mode.restores_conversation() {
            self.clear_rewind_continuation_state();
        }
        if result.mode.restores_conversation() && result.target_kind == RewindTargetKind::UserPrompt
        {
            self.remember_input_undo_state();
            self.restore_input_draft(super::input_images::draft_for_payload(
                result.prompt,
                result.images,
            ));
            self.cursor_pos = self.input.len();
            self.input_selection_anchor = None;
            self.exit_copy_selection_mode();
            self.history_draft = None;
            self.prompt_history_search = None;
            self.reset_tab_completion();
            crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(self);
            self.submit_input_on_startup = false;
            self.follow_chat_bottom();
        }
        let mut notice = format!(
            "Restored checkpoint: {} message(s) removed, {} file(s) restored.",
            result.removed_messages, result.restored_files
        );
        if !result.skipped_files.is_empty() {
            notice.push_str(&format!(
                " {} file(s) skipped: {}",
                result.skipped_files.len(),
                result.skipped_files.join(", ")
            ));
        }
        self.set_status_notice(notice);
    }
}

pub(super) async fn open_remote(app: &mut App, remote: &mut RemoteConnection) {
    if app.rewind_ui.restore_request.is_some() {
        app.set_status_notice("Wait for the checkpoint restore result");
        return;
    }
    app.rewind_ui.last_empty_escape = None;
    app.dialog = Some(Dialog::rewind_loading());
    let Some(session_id) = app.remote_session_id.clone() else {
        app.rewind_dialog_error("Wait for the session identity".into());
        return;
    };
    match remote.list_rewind_checkpoints().await {
        Ok(id) => app.rewind_ui.list_request = Some((id, session_id)),
        Err(error) => app.rewind_dialog_error(format!("Could not list checkpoints: {error}")),
    }
}

pub(super) async fn restore_remote(
    app: &mut App,
    remote: &mut RemoteConnection,
    checkpoint_id: String,
    mode: RewindMode,
) {
    if app.is_processing
        || app.pending_turn
        || app.rewind_ui.restore_request.is_some()
        || !remote.has_loaded_history()
    {
        app.rewind_dialog_error(
            "Wait for the current turn to finish before rewinding.".to_string(),
        );
        return;
    }
    let Some(session_id) = app.remote_session_id.clone() else {
        app.rewind_dialog_error("Wait for the session identity".into());
        return;
    };
    app.rewind_ui.list_request = None;
    app.rewind_ui.restore_history_received = false;
    match remote.rewind_checkpoint(checkpoint_id, mode).await {
        Ok(id) => app.rewind_ui.restore_request = Some((id, session_id, mode)),
        Err(error) => app.rewind_dialog_error(format!("Could not restore checkpoint: {error}")),
    }
}

/// Checkpoint replies belong only to the requesting window and session.
pub(super) fn handle_checkpoint_event(
    app: &mut App,
    event: &ServerEvent,
    remote: &mut impl RemoteEventState,
) -> bool {
    match event {
        ServerEvent::ConversationReplaced { session_id } => {
            if app.remote_session_id.as_ref() == Some(session_id) {
                app.wake_idle_hibernation_for("conversation_replaced");
                app.clear_rewind_continuation_state();
                if app.rewind_ui.restore_request.is_none()
                    && app.pending_remote_rewind_notice.is_none()
                {
                    app.rewind_ui.replaced_session = Some(session_id.clone());
                    app.idle_hibernation.history_reload_needed = true;
                }
                remote.clear_pending();
                remote.reset_call_output_tokens_seen();
            }
            true
        }
        ServerEvent::RewindCheckpoints {
            id,
            session_id,
            checkpoints,
        } => {
            if app
                .rewind_ui
                .list_request
                .as_ref()
                .is_some_and(|(request, session)| {
                    request == id
                        && session == session_id
                        && app.remote_session_id.as_ref() == Some(session_id)
                })
            {
                app.rewind_ui.list_request = None;
                app.apply_rewind_checkpoints(checkpoints.clone());
            }
            true
        }
        ServerEvent::RewindComplete {
            id,
            session_id,
            result,
        } => {
            if app
                .rewind_ui
                .restore_request
                .as_ref()
                .is_some_and(|(request, session, mode)| {
                    request == id
                        && session == session_id
                        && *mode == result.mode
                        && (!mode.restores_conversation() || app.rewind_ui.restore_history_received)
                        && app.remote_session_id.as_ref() == Some(session_id)
                })
            {
                app.rewind_ui.restore_request = None;
                if result.mode.restores_conversation() {
                    remote.clear_pending();
                    remote.reset_call_output_tokens_seen();
                }
                app.finish_checkpoint_rewind(result.clone());
            }
            true
        }
        ServerEvent::Error { id, message, .. }
            if app
                .rewind_ui
                .list_request
                .as_ref()
                .is_some_and(|(request, _)| request == id)
                || app
                    .rewind_ui
                    .restore_request
                    .as_ref()
                    .is_some_and(|(request, _, _)| request == id) =>
        {
            let same_session = app
                .rewind_ui
                .list_request
                .as_ref()
                .map(|(_, session)| session)
                .or_else(|| {
                    app.rewind_ui
                        .restore_request
                        .as_ref()
                        .map(|(_, session, _)| session)
                })
                == app.remote_session_id.as_ref();
            let was_restore = app.rewind_ui.restore_request.take();
            app.rewind_ui.list_request = None;
            if same_session {
                // Rejected restores send no History, so release the bootstrap gate.
                if was_restore.is_some_and(|(_, _, mode)| mode.restores_conversation()) {
                    remote.mark_history_loaded();
                }
                app.rewind_dialog_error(message.clone());
            }
            true
        }
        _ => false,
    }
}
