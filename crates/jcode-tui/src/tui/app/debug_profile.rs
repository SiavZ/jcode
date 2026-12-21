use super::*;
use std::borrow::Cow;
#[path = "debug_profile/owned.rs"]
mod owned;
#[path = "debug_profile/summary.rs"]
mod summary;
use owned::{estimate_pending_images_bytes, estimate_rendered_images_bytes};
use summary::build_debug_summary;
impl App {
    pub(in crate::tui::app) fn runtime_memory_profile(&self) -> serde_json::Value {
        self.memory_profile_value(false)
    }

    pub(in crate::tui::app) fn debug_memory_profile(&self) -> serde_json::Value {
        self.memory_profile_value(true)
    }

    fn memory_profile_value(&self, include_history: bool) -> serde_json::Value {
        let process = crate::process_memory::snapshot_with_source("client:memory");
        let markdown = crate::tui::markdown::debug_memory_profile();
        let mermaid = crate::tui::mermaid::debug_memory_profile();
        let visual_debug = crate::tui::visual_debug::debug_memory_profile();
        let ui_render = crate::tui::ui::debug_memory_profile();
        let side_panel_render = crate::tui::ui::debug_side_panel_memory_profile();
        let mcp = self
            .mcp_manager
            .try_read()
            .map(|manager| manager.debug_memory_profile())
            .ok();
        let (provider_view_source, materialized_provider_messages): (&str, Cow<'_, [Message]>) =
            if self.is_remote || !self.messages.is_empty() {
                ("resident_ui", Cow::Borrowed(&self.messages))
            } else {
                (
                    "session_materialized",
                    Cow::Owned(self.session.messages_for_provider_uncached()),
                )
            };
        let transcript_memory = crate::tui::transcript_memory_profile(
            &self.session,
            &self.messages,
            &materialized_provider_messages,
            provider_view_source,
            &self.display_messages,
            &self.side_panel,
        );

        let provider_messages_json_bytes: usize = self
            .messages
            .iter()
            .map(crate::process_memory::estimate_json_bytes)
            .sum();
        let mut provider_message_memory = ProviderMessageMemoryStats::default();
        for message in &self.messages {
            provider_message_memory.record_message(message);
        }
        let display_messages_bytes: usize = self
            .display_messages
            .iter()
            .map(estimate_display_message_bytes)
            .sum();
        let mut display_message_memory = DisplayMessageMemoryStats::default();
        for message in &self.display_messages {
            display_message_memory.record_message(message);
        }
        let streaming_tool_calls_json_bytes: usize = self
            .streaming_tool_calls
            .iter()
            .map(crate::process_memory::estimate_json_bytes)
            .sum();
        let remote_side_pane_images_bytes =
            estimate_rendered_images_bytes(&self.remote_side_pane_images);
        let remote_model_options_json_bytes: usize = self
            .remote_model_options
            .iter()
            .map(crate::process_memory::estimate_json_bytes)
            .sum();
        let remote_total_tokens_json_bytes = self
            .remote_total_tokens
            .as_ref()
            .map(crate::process_memory::estimate_json_bytes)
            .unwrap_or(0);

        let mut payload = serde_json::json!({
            "process": process,
            "session": self.session.debug_memory_profile(),
            "markdown": markdown,
            "mermaid": mermaid,
            "visual_debug": visual_debug,
            "ui_render": ui_render,
            "side_panel_render": side_panel_render,
            "ui": {
                "provider_messages": {
                    "count": self.messages.len(),
                    "json_bytes": provider_messages_json_bytes,
                    "content_blocks": provider_message_memory.content_blocks,
                    "payload_text_bytes": provider_message_memory.payload_text_bytes(),
                    "text_bytes": provider_message_memory.text_bytes,
                    "reasoning_bytes": provider_message_memory.reasoning_bytes,
                    "tool_use_input_json_bytes": provider_message_memory.tool_use_input_json_bytes,
                    "tool_result_bytes": provider_message_memory.tool_result_bytes,
                    "image_data_bytes": provider_message_memory.image_data_bytes,
                    "video_data_bytes": provider_message_memory.video_data_bytes,
                    "openai_compaction_bytes": provider_message_memory.openai_compaction_bytes,
                    "large_blob_count": provider_message_memory.large_blob_count,
                    "large_blob_bytes": provider_message_memory.large_blob_bytes,
                    "large_tool_result_count": provider_message_memory.large_tool_result_count,
                    "large_tool_result_bytes": provider_message_memory.large_tool_result_bytes,
                    "max_block_bytes": provider_message_memory.max_block_bytes,
                },
                "display_messages": {
                    "count": self.display_messages.len(),
                    "estimate_bytes": display_messages_bytes,
                    "role_bytes": display_message_memory.role_bytes,
                    "content_bytes": display_message_memory.content_bytes,
                    "tool_call_text_bytes": display_message_memory.tool_call_text_bytes,
                    "title_bytes": display_message_memory.title_bytes,
                    "tool_data_json_bytes": display_message_memory.tool_data_json_bytes,
                    "large_content_count": display_message_memory.large_content_count,
                    "large_content_bytes": display_message_memory.large_content_bytes,
                    "max_content_bytes": display_message_memory.max_content_bytes,
                },
                "transcript_memory": transcript_memory,
                "input": {
                    "text_bytes": self.input.len(),
                    "cursor_pos": self.cursor_pos,
                },
                "streaming": {
                    "streaming_text_bytes": self.streaming.streaming_text.len(),
                    "thinking_buffer_bytes": self.thinking_buffer.len(),
                    "stream_buffer": self.stream_buffer.debug_memory_profile(),
                    "streaming_tool_calls_count": self.streaming_tool_calls.len(),
                    "streaming_tool_calls_json_bytes": streaming_tool_calls_json_bytes,
                },
                "queued_messages": {
                    "visible_count": self.queued_messages.len(),
                    "visible_text_bytes": estimate_string_vec_bytes(&self.queued_messages),
                    "hidden_count": self.hidden_queued_system_messages.len(),
                    "hidden_text_bytes": estimate_string_vec_bytes(&self.hidden_queued_system_messages),
                },
                "clipboard_and_input_media": {
                    "pasted_contents_count": self.pasted_contents.len(),
                    "pasted_contents_bytes": estimate_string_vec_bytes(&self.pasted_contents),
                    "pending_images_count": self.pending_images.len(),
                    "pending_images_bytes": estimate_pending_images_bytes(&self.pending_images),
                },
                "images_and_views": {
                    "remote_side_pane_images_count": self.remote_side_pane_images.len(),
                    "remote_side_pane_images_bytes": remote_side_pane_images_bytes,
                },
                "remote_state": {
                    "available_entries_count": self.remote_available_entries.len(),
                    "available_entries_bytes": estimate_string_vec_bytes(&self.remote_available_entries),
                    "model_options_count": self.remote_model_options.len(),
                    "model_options_json_bytes": remote_model_options_json_bytes,
                    "skills_count": self.remote_skills.len(),
                    "skills_bytes": estimate_string_vec_bytes(&self.remote_skills),
                    "mcp_servers_count": self.remote_mcp_servers.len(),
                    "mcp_servers_bytes": estimate_string_vec_bytes(&self.remote_mcp_servers),
                    "mcp_server_names_count": self.mcp_server_names.len(),
                    "mcp_server_names_bytes": estimate_pair_vec_bytes(&self.mcp_server_names),
                    "remote_total_tokens_json_bytes": remote_total_tokens_json_bytes,
                },
                "skills": {
                    "available_count": self.current_skills_snapshot().list().len(),
                },
                "mcp": mcp,
            },
        });

        if include_history {
            payload["app_owned"] = self.debug_app_owned_memory_profile();
            payload["summary"] = build_debug_summary(&payload);
            payload["history"] = serde_json::to_value(crate::process_memory::history(64))
                .unwrap_or_else(|_| serde_json::Value::Array(Vec::new()));
        }

        payload
    }
}

fn estimate_display_message_bytes(message: &DisplayMessage) -> usize {
    message.role.len()
        + message.content.len()
        + message
            .tool_calls
            .iter()
            .map(|call| call.len())
            .sum::<usize>()
        + message.title.as_ref().map(|title| title.len()).unwrap_or(0)
        + message
            .tool_data
            .as_ref()
            .map(crate::process_memory::estimate_json_bytes)
            .unwrap_or(0)
}

fn estimate_string_vec_bytes(values: &[String]) -> usize {
    values.iter().map(|value| value.capacity()).sum()
}

fn estimate_pair_vec_bytes(values: &[(String, usize)]) -> usize {
    values.iter().map(|(name, _)| name.capacity()).sum()
}

const LARGE_DISPLAY_BLOB_THRESHOLD_BYTES: usize = 16 * 1024;

#[derive(Default)]
struct ProviderMessageMemoryStats {
    content_blocks: usize,
    text_bytes: usize,
    reasoning_bytes: usize,
    tool_use_input_json_bytes: usize,
    tool_result_bytes: usize,
    image_data_bytes: usize,
    video_data_bytes: usize,
    openai_compaction_bytes: usize,
    large_blob_count: usize,
    large_blob_bytes: usize,
    large_tool_result_count: usize,
    large_tool_result_bytes: usize,
    max_block_bytes: usize,
}

impl ProviderMessageMemoryStats {
    fn record_bytes(&mut self, bytes: usize) {
        self.max_block_bytes = self.max_block_bytes.max(bytes);
        if bytes >= LARGE_DISPLAY_BLOB_THRESHOLD_BYTES {
            self.large_blob_count += 1;
            self.large_blob_bytes += bytes;
        }
    }

    fn record_message(&mut self, message: &crate::message::Message) {
        for block in &message.content {
            self.content_blocks += 1;
            match block {
                crate::message::ContentBlock::Text { text, .. } => {
                    self.text_bytes += text.len();
                    self.record_bytes(text.len());
                }
                crate::message::ContentBlock::Reasoning { text }
                | crate::message::ContentBlock::ReasoningTrace { text } => {
                    self.reasoning_bytes += text.len();
                    self.record_bytes(text.len());
                }
                crate::message::ContentBlock::AnthropicThinking {
                    thinking,
                    signature,
                } => {
                    let bytes = thinking.len() + signature.len();
                    self.reasoning_bytes += bytes;
                    self.record_bytes(bytes);
                }
                crate::message::ContentBlock::OpenAIReasoning {
                    id,
                    summary,
                    encrypted_content,
                    status,
                } => {
                    let bytes = id.len()
                        + summary.iter().map(String::len).sum::<usize>()
                        + encrypted_content.as_ref().map(String::len).unwrap_or(0)
                        + status.as_ref().map(String::len).unwrap_or(0);
                    self.reasoning_bytes += bytes;
                    self.record_bytes(bytes);
                }
                crate::message::ContentBlock::ToolUse { input, .. } => {
                    let bytes = crate::process_memory::estimate_json_bytes(input);
                    self.tool_use_input_json_bytes += bytes;
                    self.record_bytes(bytes);
                }
                crate::message::ContentBlock::ToolResult { content, .. } => {
                    self.tool_result_bytes += content.len();
                    if content.len() >= LARGE_DISPLAY_BLOB_THRESHOLD_BYTES {
                        self.large_tool_result_count += 1;
                        self.large_tool_result_bytes += content.len();
                    }
                    self.record_bytes(content.len());
                }
                crate::message::ContentBlock::Image { data, .. } => {
                    self.image_data_bytes += data.len();
                    self.record_bytes(data.len());
                }
                crate::message::ContentBlock::Video { data, .. } => {
                    self.video_data_bytes += data.len();
                    self.record_bytes(data.len());
                }
                crate::message::ContentBlock::OpenAICompaction { encrypted_content } => {
                    self.openai_compaction_bytes += encrypted_content.len();
                    self.record_bytes(encrypted_content.len());
                }
                crate::message::ContentBlock::ToolReference { tool_name, .. } => {
                    self.record_bytes(tool_name.len());
                }
                crate::message::ContentBlock::ProviderNative { item, .. } => {
                    let bytes = crate::process_memory::estimate_json_bytes(item);
                    self.tool_result_bytes += bytes;
                    self.record_bytes(bytes);
                }
            }
        }
    }

    fn payload_text_bytes(&self) -> usize {
        self.text_bytes
            + self.reasoning_bytes
            + self.tool_result_bytes
            + self.image_data_bytes
            + self.video_data_bytes
            + self.openai_compaction_bytes
    }
}

#[derive(Default)]
struct DisplayMessageMemoryStats {
    role_bytes: usize,
    content_bytes: usize,
    tool_call_text_bytes: usize,
    title_bytes: usize,
    tool_data_json_bytes: usize,
    large_content_count: usize,
    large_content_bytes: usize,
    max_content_bytes: usize,
}

impl DisplayMessageMemoryStats {
    fn record_message(&mut self, message: &DisplayMessage) {
        self.role_bytes += message.role.len();
        self.content_bytes += message.content.len();
        self.tool_call_text_bytes += message
            .tool_calls
            .iter()
            .map(|call| call.len())
            .sum::<usize>();
        self.title_bytes += message.title.as_ref().map(|title| title.len()).unwrap_or(0);
        self.tool_data_json_bytes += message
            .tool_data
            .as_ref()
            .map(crate::process_memory::estimate_json_bytes)
            .unwrap_or(0);
        self.max_content_bytes = self.max_content_bytes.max(message.content.len());
        if message.content.len() >= LARGE_DISPLAY_BLOB_THRESHOLD_BYTES {
            self.large_content_count += 1;
            self.large_content_bytes += message.content.len();
        }
    }
}
