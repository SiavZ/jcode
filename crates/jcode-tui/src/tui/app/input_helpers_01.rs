// Purpose: Drain queued work through interactive turns and flush pending session saves.
// Invariants: Respect handoff and recovery stops and retain the pending-save flag after a write error.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/render/user_input.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/input_submission_limits.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_system_reminder.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/checkpoint_input.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
use super::*;

impl App {
    /// Process all queued messages (combined into a single request)
    /// Loops until queue is empty (in case more messages are queued during processing)
    pub(in crate::tui::app) async fn process_queued_messages(
        &mut self,
        terminal: &mut DefaultTerminal,
        event_stream: &mut EventStream,
    ) {
        while !self.cloud_handoff_blocks_work()
            && (!self.queued_messages.is_empty()
                || !self.hidden_queued_system_messages.is_empty()
                || self.has_pending_cloud_recovery())
        {
            let (has_combined, preserve_visible_turn) = self.prepare_queued_local_turn();
            self.clear_streaming_render_state();
            self.stream_buffer.clear();
            self.thought_line_inserted = false;
            self.thinking_prefix_emitted = false;
            self.thinking_buffer.clear();
            self.streaming_tool_calls.clear();
            self.streaming.streaming_input_tokens = 0;
            self.streaming.streaming_output_tokens = 0;
            self.streaming.streaming_cache_read_tokens = None;
            self.streaming.streaming_cache_creation_tokens = None;
            self.kv_cache.current_api_usage_recorded = false;
            self.upstream_provider = None;
            self.status_detail = None;
            self.streaming.streaming_tps_start = None;
            self.streaming.streaming_tps_elapsed = Duration::ZERO;
            self.streaming.streaming_tps_collect_output = false;
            self.streaming.streaming_total_output_tokens = 0;
            self.streaming.streaming_tps_observed_output_tokens = 0;
            self.streaming.streaming_tps_observed_elapsed = Duration::ZERO;
            self.processing_started = Some(Instant::now());
            if has_combined {
                if preserve_visible_turn {
                    self.visible_turn_started.get_or_insert_with(Instant::now);
                } else {
                    self.visible_turn_started = Some(Instant::now());
                }
            }
            self.is_processing = true;
            self.status = ProcessingStatus::Sending;

            match self
                .run_turn_interactive(terminal, event_stream, None)
                .await
            {
                Ok(()) => {
                    self.last_stream_error = None;
                    self.local_usage_limit_resume_attempts = 0;
                    self.last_submitted_input = None;
                }
                Err(e) => {
                    let err_str = crate::util::format_error_chain(&e);
                    if is_request_payload_too_large_error(&err_str) {
                        if !self
                            .try_recover_payload_too_large_and_retry(terminal, event_stream)
                            .await
                        {
                            self.handle_turn_error(err_str);
                        }
                    } else if is_context_limit_error(&err_str) {
                        if self
                            .try_auto_compact_and_retry(terminal, event_stream)
                            .await
                        {
                            // Successfully recovered
                        } else {
                            self.handle_turn_error(err_str);
                        }
                    } else {
                        self.handle_turn_error(err_str);
                    }
                }
            }
            if self.local_usage_limit_resume_attempts > 0 {
                break;
            }
            // Loop will check if more messages were queued during this turn
        }
    }

    pub(in crate::tui::app) fn queue_message(&mut self) {
        queue_message(self);
    }

    /// Send an interleave message immediately to the server as a soft interrupt.
    /// Skips the intermediate buffer stage - goes directly to pending_soft_interrupts.
    pub(in crate::tui::app) async fn send_interleave_now(
        &mut self,
        content: String,
        images: Vec<(String, String)>,
        remote: &mut crate::tui::backend::RemoteConnection,
    ) {
        remote::send_interleave_now(self, content, images, remote).await;
    }

    /// Retrieve all pending unsent messages into the input for editing.
    /// Priority: pending soft interrupts first, then interleave, then queued.
    /// Returns true if pending soft interrupts were retrieved (caller should cancel on server).
    pub(in crate::tui::app) fn retrieve_pending_message_for_edit(&mut self) -> bool {
        retrieve_pending_message_for_edit(self)
    }

    pub(in crate::tui::app) fn send_action(&self, shift: bool) -> SendAction {
        send_action(self, shift)
    }

    /// Prepare the next queued turn without entering the terminal/provider loop.
    pub(in crate::tui::app) fn prepare_queued_local_turn(&mut self) -> (bool, bool) {
        let queued_messages = std::mem::take(&mut self.queued_messages);
        let hidden_reminders = std::mem::take(&mut self.hidden_queued_system_messages);
        let (messages, reminder, display_system_messages) =
            super::super::helpers::partition_queued_messages(queued_messages, hidden_reminders);
        let combined = messages.join("\n\n");
        let has_combined = !combined.is_empty()
            || (!messages.is_empty() && !self.queued_message_images.is_empty());
        let preserve_visible_turn =
            super::super::commands::queued_messages_are_only_pokes(&messages);
        if !messages.is_empty() && !preserve_visible_turn {
            self.automatic_failover_targets.clear();
            self.automatic_failover_stopped = false;
        }
        self.commit_pending_streaming_assistant_message();
        for msg in display_system_messages {
            self.push_display_message(DisplayMessage::system(msg));
        }
        for msg in &messages {
            if !super::super::commands::is_poke_message(msg) {
                self.push_display_message(DisplayMessage::user(msg.clone()));
            }
        }
        let turn_reminder = merge_turn_reminders(reminder, mission_turn_reminder(&self.session.id));
        let turn_reminder =
            merge_turn_reminders(turn_reminder, self.take_cloud_recovery_reminder());
        if has_combined {
            self.append_queued_user_payload(&combined);
        } else {
            // A discarded user queue must not attach stale images to a later turn.
            self.queued_message_images.clear();
        }
        self.append_turn_system_reminder(turn_reminder);
        self.session_save_pending = true;
        (has_combined, preserve_visible_turn)
    }

    /// Commit the combined queued user turn at the real provider/session boundary.
    /// Taking attachments here keeps them out of unrelated composer submissions.
    pub(in crate::tui::app) fn append_queued_user_payload(&mut self, combined: &str) {
        let rewind_checkpoint_id = match crate::session::is_authentic_user_input(
            combined,
            !self.queued_message_images.is_empty(),
        )
        .then(|| self.session.create_rewind_checkpoint(combined))
        .transpose()
        {
            Ok(checkpoint) => checkpoint.map(|checkpoint| checkpoint.id),
            Err(error) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Could not create rewind checkpoint: {error}"
                )));
                None
            }
        };
        let images = std::mem::take(&mut self.queued_message_images);
        self.add_provider_message(Message::user_with_images(combined, images.clone()));
        let mut blocks: Vec<ContentBlock> = images
            .into_iter()
            .map(|(media_type, data)| ContentBlock::Image { media_type, data })
            .collect();
        blocks.push(ContentBlock::Text {
            text: combined.to_string(),
            cache_control: None,
        });
        self.session.add_message(Role::User, blocks);
        self.bind_local_rewind_checkpoint(rewind_checkpoint_id);
    }
}
