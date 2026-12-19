// Purpose: Track tool boundaries, provider results, generated images and native bridge execution.
// Invariants: Match calls by ID, preserve native replay positions and only attach image context for capable providers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn/tool_events.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory/activity.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-provider-core/src/native_tool.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/swarm_hint.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn_prepared_turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── crates/jcode-tui/src/tui/backend/debug_events.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn/tool_events.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// └── crates/jcode-tui/src/tui/app/turn/events.rs
use super::*;

impl App {
    pub(super) fn start_streamed_tool(
        &mut self,
        response: &mut TurnResponse,
        id: String,
        name: String,
    ) {
        self.streaming.response_output.tool();
        self.usage_reset.openai_quota_rejected = false;
        // Tool input JSON is still provider-generated output and is
        // included in provider output-token usage. Keep the TPS timer
        // running until the tool call has finished streaming; actual
        // tool execution is excluded below at ToolUseEnd.
        self.resume_streaming_tps();
        self.clear_active_experimental_feature_notice();
        self.broadcast_debug(crate::tui::backend::DebugEvent::ToolStart {
            id: id.clone(),
            name: name.clone(),
        });
        // Close any open reasoning region before committing the
        // assistant message so the blockquote is well-formed.
        if self.reasoning_streaming {
            self.close_reasoning_region(None);
        }
        self.commit_pending_streaming_assistant_message();
        // Update status to show tool in progress
        self.status = ProcessingStatus::RunningTool(name.clone());
        if matches!(name.as_str(), "memory") {
            crate::memory::set_state(crate::tui::info_widget::MemoryState::Embedding);
        }
        self.streaming_tool_calls.push(ToolCall {
            id: id.clone(),
            name: name.clone(),
            input: serde_json::Value::Null,
            intent: None,
            thought_signature: None,
        });
        response.pending_tools.start(ToolCall {
            id,
            name,
            input: serde_json::Value::Null,
            intent: None,
            thought_signature: None,
        });
    }
    pub(super) fn finish_streamed_tool(
        &mut self,
        response: &mut TurnResponse,
        id: Option<&str>,
    ) -> bool {
        // Provider output generation for this tool call is complete,
        // but final usage often arrives after MessageEnd. Keep
        // collecting output-token deltas while excluding tool runtime.
        if let Some(tool) = response.pending_tools.finish(id) {
            if response.pending_tools.is_empty() {
                self.pause_streaming_tps(true);
            }
            if let Some(key) = Self::experimental_feature_key_for_tool(&tool) {
                self.note_experimental_feature_use(key);
            }
            if tool.name == "swarm" {
                self.maybe_surface_swarm_config_hint();
            }
            if let Some(streaming_tool) = self
                .streaming_tool_calls
                .iter_mut()
                .find(|tc| tc.id == tool.id)
            {
                streaming_tool.input = tool.input.clone();
                streaming_tool.intent = tool.intent.clone();
            }
            self.broadcast_debug(crate::tui::backend::DebugEvent::ToolExec {
                id: tool.id.clone(),
                name: tool.name.clone(),
            });
            self.commit_pending_streaming_assistant_message();

            // Add tool call as its own display message
            self.push_display_message(DisplayMessage {
                role: "tool".to_string(),
                content: tool.name.clone(),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: Some(tool.clone()),
            });

            response.tool_calls.push(tool);
            return true;
        }
        false
    }
    pub(super) fn receive_sdk_tool_result(
        &mut self,
        response: &mut TurnResponse,
        tool_use_id: String,
        content: String,
        is_error: bool,
    ) {
        // SDK already executed this tool
        self.tool_result_ids.insert(tool_use_id.clone());
        // Find the tool name from our tracking
        let tool_name = self
            .streaming_tool_calls
            .iter()
            .find(|tc| tc.id == tool_use_id)
            .map(|tc| tc.name.clone())
            .unwrap_or_default();

        self.broadcast_debug(crate::tui::backend::DebugEvent::ToolDone {
            id: tool_use_id.clone(),
            name: tool_name.clone(),
            output: content.clone(),
            is_error,
        });

        // Update the tool's DisplayMessage with the output (if it exists)
        if let Some(dm) = self
            .display_messages
            .iter_mut()
            .rev()
            .find(|dm| dm.tool_data.as_ref().map(|td| &td.id) == Some(&tool_use_id))
        {
            dm.duration_secs = DisplayMessage::tool_duration_from_output(&content);
            dm.content = content.clone();
            self.bump_display_messages_version();
        }

        // Clear this tool from streaming_tool_calls
        self.streaming_tool_calls.retain(|tc| tc.id != tool_use_id);

        // Reset status back to Streaming
        self.status = ProcessingStatus::Streaming;

        response
            .sdk_tool_results
            .insert(tool_use_id, (content, is_error));
    }
    pub(super) fn record_native_item(
        &mut self,
        response: &mut TurnResponse,
        native_provider: String,
        item: serde_json::Value,
    ) {
        if let Some(display) =
            crate::message::provider_native::provider_native_display(&native_provider, &item)
            && let Some(output) = display.output
        {
            self.pause_streaming_tps(false);
            self.commit_pending_streaming_assistant_message();
            let input = display
                .input
                .unwrap_or_else(|| response.provider_native_items.call_input(&display.id));
            let tool_call = ToolCall {
                intent: ToolCall::intent_from_input(&input),
                id: display.id,
                name: display.name,
                input,
                thought_signature: None,
            };
            self.push_display_message(DisplayMessage {
                role: "tool".to_string(),
                content: output,
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: Some(tool_call),
            });
            self.status = ProcessingStatus::Streaming;
        }
        response
            .provider_native_items
            .push(response.text_content.len(), native_provider, item);
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Generated image events arrive as separate stream fields that are rendered together"
    )]
    pub(super) fn display_generated_image(
        &mut self,
        response: &mut TurnResponse,
        provider: &dyn Provider,
        id: String,
        path: String,
        metadata_path: Option<String>,
        output_format: String,
        revised_prompt: Option<String>,
    ) {
        self.pause_streaming_tps(false);
        self.commit_pending_streaming_assistant_message();
        let input = crate::message::generated_image_tool_input(
            &path,
            metadata_path.as_deref(),
            &output_format,
            revised_prompt.as_deref(),
        );
        let tool_call = ToolCall {
            id: id.clone(),
            name: crate::message::GENERATED_IMAGE_TOOL_NAME.to_string(),
            input,
            intent: Some("OpenAI native image generation".to_string()),
            thought_signature: None,
        };
        let summary = crate::message::generated_image_summary(
            &path,
            metadata_path.as_deref(),
            &output_format,
            revised_prompt.as_deref(),
        );
        self.push_display_message(DisplayMessage {
            role: "tool".to_string(),
            content: summary,
            tool_calls: vec![],
            duration_secs: None,
            title: Some("Generated image".to_string()),
            tool_data: Some(tool_call),
        });
        if let Some(image) =
            crate::message::generated_image_rendered_image(&id, &path, &output_format)
        {
            self.append_live_inline_images(vec![image]);
        }
        if provider.supports_image_input() {
            if let Some(blocks) = crate::message::generated_image_visual_context_blocks(
                &path,
                metadata_path.as_deref(),
                &output_format,
                revised_prompt.as_deref(),
            ) {
                response.generated_image_contexts.push(blocks);
            } else {
                crate::logging::warn(&format!(
                    "Generated image was not attached as visual context: {}",
                    path
                ));
            }
        }
        self.status = ProcessingStatus::Streaming;
    }
    pub(super) async fn execute_native_tool_request(
        &mut self,
        request_id: String,
        tool_name: String,
        input: serde_json::Value,
    ) {
        // Execute native tool and send result back to SDK bridge
        let ctx = crate::tool::ToolContext {
            session_id: self.session_id().to_string(),
            message_id: self.session_id().to_string(),
            tool_call_id: request_id.clone(),
            working_dir: self.session.working_dir.as_deref().map(PathBuf::from),
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: crate::tool::ToolExecutionMode::AgentTurn,
        };
        let tool_result = self
            .registry
            .execute(
                &tool_name,
                crate::message::ToolCall::normalize_input_to_object(input),
                ctx,
            )
            .await;
        crate::telemetry::record_tool_call();
        if tool_result.is_err() {
            crate::telemetry::record_tool_failure();
        }
        let native_result = match tool_result {
            Ok(output) => crate::provider::NativeToolResult::from_tool_output(request_id, output),
            Err(e) => crate::provider::NativeToolResult::error(request_id, e.to_string()),
        };
        if let Some(sender) = self.provider.native_result_sender() {
            let _ = sender.send(native_result).await;
        }
    }
}
