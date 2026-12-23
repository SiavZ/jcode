// Purpose: Accumulate per-request output and commit assistant history, compaction, display text and generated image context.
// Invariants: Preserve native item order and close live reasoning before clearing the streaming buffers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/usage.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── crates/jcode-tui/src/tui/app/turn_wait.rs
// ├── external: anyhow [runtime]
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// └── crates/jcode-tui/src/tui/app/turn/tool_events.rs
use super::*;
use anyhow::Context;
#[derive(Default)]
pub(super) struct TurnResponse {
    pub(super) text_content: String,
    pub(super) tool_calls: Vec<ToolCall>,
    pub(super) pending_tools: PendingStreamingTools,
    pub(super) generated_image_contexts: Vec<Vec<ContentBlock>>,
    pub(super) call_output_tokens_seen: u64,
    pub(super) serving_auth: Option<jcode_provider_core::ServingAuth>,
    // Applied to the session only once the attempt is accepted.
    pub(super) response_session_id: Option<String>,
    // Track tool results from provider (already executed by Claude Code CLI)
    pub(super) sdk_tool_results: std::collections::HashMap<String, (String, bool)>,
    pub(super) provider_name: String,
    pub(super) store_reasoning_content: bool,
    pub(super) reasoning_content: String,
    pub(super) reasoning_signature: String,
    // Provider-executed tool items (e.g. native web search), stored
    // verbatim at their position in the response for exact replay.
    pub(super) provider_native_items: crate::message::provider_native::ProviderNativeItems,
    pub(super) openai_native_compaction: Option<(String, usize)>,
}

impl App {
    pub(super) fn commit_turn_history(
        &mut self,
        response: &TurnResponse,
        stored_usage: Option<crate::session::StoredTokenUsage>,
        interrupted: bool,
    ) -> Result<Option<String>> {
        // Add assistant message to history
        let mut content_blocks = Vec::new();
        if !response.provider_native_items.is_empty() {
            content_blocks.extend(
                response
                    .provider_native_items
                    .interleave(&response.text_content),
            );
        } else if !response.text_content.is_empty() {
            content_blocks.push(ContentBlock::Text {
                text: response.text_content.clone(),
                cache_control: None,
            });
        }
        crate::message::push_reasoning_blocks(
            &mut content_blocks,
            &response.provider_name,
            &response.reasoning_content,
            Some(&response.reasoning_signature),
            response.store_reasoning_content,
        );
        for tc in &response.tool_calls {
            content_blocks.push(tc.to_tool_use_block());
        }

        let assistant_message_id = if !content_blocks.is_empty() {
            crate::telemetry::record_assistant_response();
            let content_clone = content_blocks.clone();
            self.add_provider_message(Message {
                role: Role::Assistant,
                content: content_blocks.into(),
                timestamp: Some(chrono::Utc::now()),
                tool_duration_ms: None,
            });
            let message_id =
                self.session
                    .add_message_ext(Role::Assistant, content_clone, None, stored_usage);
            self.session.save().context(INFERENCE_NO_REPLAY)?;
            Some(message_id)
        } else {
            if !interrupted {
                self.session
                    .record_omitted_response()
                    .context(INFERENCE_NO_REPLAY)?;
            }
            None
        };
        Ok(assistant_message_id)
    }

    /// Returns true when the user cancelled and the turn is over; otherwise
    /// an interleaved message was queued and the turn loop continues.
    pub(super) fn finish_interrupted_turn(&mut self) -> bool {
        self.commit_pending_streaming_assistant_message();
        if self.cancel_requested {
            self.cancel_inline_turn();
            return true;
        }
        if let Some(message) = self.interleave_message.take() {
            self.poke_timing.guard = Default::default();
            let user =
                Message::user_with_images(&message, std::mem::take(&mut self.interleave_images));
            self.session.add_message(Role::User, user.content.clone());
            self.add_provider_message(user);
            self.push_display_message(DisplayMessage::user(message));
        }
        self.clear_streaming_render_state();
        self.streaming_tool_calls.clear();
        self.stream_buffer.clear();
        false
    }

    pub(super) fn commit_turn_display(&mut self, response: &mut TurnResponse) -> Result<()> {
        if let Some((encrypted_content, compacted_count)) = response.openai_native_compaction.take()
        {
            self.apply_openai_native_compaction(encrypted_content, compacted_count)?;
        }

        // Add remaining text to display
        let duration = self.display_turn_duration_secs();

        // Flush any remaining buffered text
        let ops = self.stream_buffer.flush();
        self.apply_stream_ops(ops);
        // The turn can finish with a reasoning region still open (reasoning
        // streamed but no answer text / explicit close followed). Close it as
        // a hard message boundary so the live-rendered reasoning is
        // anchored/retained instead of being silently stripped by
        // `collapse_reasoning_for_commit`.
        if self.reasoning_streaming {
            self.close_reasoning_region(None);
        }

        if response.tool_calls.is_empty() {
            // No tool calls - display full text_content
            if !response.text_content.is_empty() {
                self.push_display_message(DisplayMessage {
                    role: "assistant".to_string(),
                    content: response.text_content.clone(),
                    tool_calls: vec![],
                    duration_secs: duration,
                    title: None,
                    tool_data: None,
                });
                self.push_turn_footer(duration);
            }
        } else {
            // Had tool calls - only display text that came AFTER the last tool
            // (text before each tool was already committed in ToolUseEnd handler)
            if !self.streaming.streaming_text.is_empty() {
                let content =
                    self.collapse_reasoning_for_commit(self.streaming.streaming_text.clone());
                if !content.trim().is_empty() {
                    self.push_display_message(DisplayMessage {
                        role: "assistant".to_string(),
                        content,
                        tool_calls: vec![],
                        duration_secs: duration,
                        title: None,
                        tool_data: None,
                    });
                }
            }
            if self.has_streaming_footer_stats() {
                self.push_turn_footer(duration);
            }
        }
        self.clear_streaming_render_state();
        self.stream_buffer.clear();
        self.streaming_tool_calls.clear();
        Ok(())
    }
    pub(super) fn append_generated_contexts(
        &mut self,
        generated_image_contexts: Vec<Vec<ContentBlock>>,
    ) {
        if !generated_image_contexts.is_empty() {
            for blocks in generated_image_contexts {
                self.add_provider_message(Message {
                    role: Role::User,
                    content: blocks.clone().into(),
                    timestamp: Some(chrono::Utc::now()),
                    tool_duration_ms: None,
                });
                self.session.add_message(Role::User, blocks);
            }
            let _ = self.session.save();
        }
    }
}
