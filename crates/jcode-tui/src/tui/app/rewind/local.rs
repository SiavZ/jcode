// Purpose: Apply local checkpoint, message rewind and undo results to the provider and visible transcript.
// Invariants: Clear interrupted work when replacing history and retain a pending provider reset until it succeeds.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-session-types/src/rewind.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/rewind/drafts.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// └── crates/jcode-tui/src/tui/app/turn.rs
use super::*;

impl App {
    pub(in crate::tui::app) async fn process_local_rewind(&mut self) {
        let Some((checkpoint_id, mode)) = self.rewind_ui.local_restore.take() else {
            return;
        };
        if self.is_processing || self.pending_turn {
            self.rewind_dialog_error(
                "Wait for the current turn to finish before rewinding.".to_string(),
            );
            return;
        }
        let previous_message_count = self.session.messages.len();
        let undo = (mode == RewindMode::ConversationOnly
            && checkpoint_id.starts_with("assistant:"))
        .then(|| LocalRewindUndoSnapshot {
            messages: self.session.messages.clone(),
            visible_message_count: self.session.rewind_target_count(),
        });
        let result = self.session.rewind_checkpoint(&checkpoint_id, mode).await;
        self.apply_local_rewind_result(previous_message_count, result, undo)
            .await;
    }

    pub(in crate::tui::app) async fn apply_local_rewind_result(
        &mut self,
        previous_message_count: usize,
        result: std::result::Result<RewindResult, String>,
        undo: Option<LocalRewindUndoSnapshot>,
    ) {
        let conversation_changed = self.session.messages.len() != previous_message_count;
        let reset_result = if conversation_changed {
            self.reconcile_local_rewind_conversation();
            // Install before awaiting provider reset: cancellation or a reset
            // error must not lose undo for an already committed truncation.
            if self.session.messages.len() < previous_message_count {
                self.rewind_undo_snapshot = undo;
            }
            self.ensure_local_rewind_provider_reset().await
        } else {
            Ok(())
        };
        match result {
            Ok(result) => {
                self.finish_checkpoint_rewind(result);
                if let Err(error) = reset_result {
                    self.set_status_notice(format!("Conversation restored; {error}"));
                }
            }
            Err(error) => {
                let error = match reset_result {
                    Ok(()) => error,
                    Err(reset_error) => format!("{error}; {reset_error}"),
                };
                self.rewind_dialog_error(error);
            }
        }
    }

    pub(in crate::tui::app) fn rewind_local_to_message(&mut self, message_index: usize) {
        let targets = self.session.rewind_target_stored_indices();
        let Some(&stored_index) = message_index
            .checked_sub(1)
            .and_then(|index| targets.get(index))
        else {
            self.push_display_message(DisplayMessage::error(format!(
                "Invalid message number: {}. Valid range: 1-{}",
                message_index,
                targets.len()
            )));
            return;
        };
        let snapshot = LocalRewindUndoSnapshot {
            messages: self.session.messages.clone(),
            visible_message_count: targets.len(),
        };
        let removed = targets.len() - message_index;
        let previous_len = self.session.messages.len();
        let result = self.session.rewind_conversation_to_len(stored_index + 1);
        if self.session.messages.len() < previous_len {
            self.reconcile_local_rewind_conversation();
            self.rewind_undo_snapshot = Some(snapshot);
        }
        match result {
            Ok(()) => self.push_display_message(DisplayMessage::system(format!(
                "✓ Rewound to message {}. Removed {} message{}. Undo anytime with /rewind undo.",
                message_index,
                removed,
                if removed == 1 { "" } else { "s" }
            ))),
            Err(error) => self.push_display_message(DisplayMessage::error(format!(
                "Could not finish conversation rewind: {error:#}"
            ))),
        }
    }

    pub(in crate::tui::app) fn undo_local_rewind(&mut self) {
        let Some(snapshot) = self.rewind_undo_snapshot.take() else {
            self.push_display_message(DisplayMessage::system("No rewind to undo.".to_string()));
            return;
        };
        let restored = snapshot
            .visible_message_count
            .saturating_sub(self.session.rewind_target_count());
        let previous_ids = self
            .session
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>();
        let result = self
            .session
            .restore_rewind_messages(snapshot.messages.clone());
        let changed = !self
            .session
            .messages
            .iter()
            .map(|message| &message.id)
            .eq(previous_ids.iter());
        if result.is_err() && !changed {
            self.rewind_undo_snapshot = Some(snapshot);
        } else {
            self.reconcile_local_rewind_conversation();
        }
        match result {
            Ok(()) => self.push_display_message(DisplayMessage::system(format!(
                "✓ Undid rewind. Restored {} message{}.",
                restored,
                if restored == 1 { "" } else { "s" }
            ))),
            Err(error) => self.push_display_message(DisplayMessage::error(format!(
                "Could not finish rewind undo: {error:#}"
            ))),
        }
    }

    fn reconcile_local_rewind_conversation(&mut self) {
        crate::session_telemetry::clear_context(&self.session.id);
        self.restore_local_usage();
        self.provider_session_id = None;
        self.session.provider_session_id = None;
        self.rewind_undo_snapshot = None;
        self.rewind_ui.local_provider_reset_pending = true;
        self.clear_rewind_continuation_state();
        let provider_messages = self.session.messages_for_provider_uncached();
        self.replace_provider_messages(provider_messages);
        self.clear_display_messages();
        self.stream_buffer.clear();
        self.clear_streaming_render_state();
        self.streaming_tool_calls.clear();
        let restored = crate::session::render_messages(&self.session)
            .into_iter()
            .map(|rendered| DisplayMessage {
                role: rendered.role,
                content: rendered.content,
                tool_calls: rendered.tool_calls,
                duration_secs: None,
                title: None,
                tool_data: rendered.tool_data,
            })
            .collect();
        self.replace_display_messages(restored);
        self.follow_chat_bottom();
    }

    pub(in crate::tui::app) async fn ensure_local_rewind_provider_reset(&mut self) -> Result<()> {
        if self.rewind_ui.local_provider_reset_pending {
            self.provider
                .reset_conversation_state()
                .await
                .map_err(|error| {
                    anyhow::anyhow!("provider reset failed, retry before continuing: {error}")
                })?;
            self.rewind_ui.local_provider_reset_pending = false;
        }
        Ok(())
    }
}
