// Purpose: Apply text, reasoning, tool, image, batch and cache deltas to an active stream.
// Invariants: Respect reasoning visibility and keep incremental tool input associated with the correct call.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/cache_miss.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/swarm_hint.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// └── external: serde_json [runtime]
use super::*;

pub(super) fn handle(
    app: &mut App,
    event: ServerEvent,
    remote: &mut impl RemoteEventState,
    eager_stream_redraw: bool,
) -> bool {
    match event {
        ServerEvent::TextDelta { text } => {
            if !text.is_empty() {
                app.usage_reset.openai_quota_rejected = false;
            }
            if let Some(thought_line) = App::extract_thought_line(&text) {
                let ops = app.stream_buffer.flush();
                app.apply_stream_ops(ops);
                app.insert_thought_line(thought_line);
                return eager_stream_redraw;
            }
            app.stream_message_ended = false;
            app.note_output_for_cost(&text);
            app.streaming.response_output.text(&text);
            let mut needs_redraw = false;
            if matches!(
                app.status,
                ProcessingStatus::Sending
                    | ProcessingStatus::Connecting(_)
                    | ProcessingStatus::Thinking(_)
            ) || (app.is_processing && matches!(app.status, ProcessingStatus::Idle))
            {
                app.status = ProcessingStatus::Streaming;
                needs_redraw = true;
            }
            app.resume_streaming_tps();
            let ops = app.stream_buffer.push_text(&text);
            if app.apply_stream_ops(ops) {
                needs_redraw = true;
            }
            app.last_stream_activity = Some(Instant::now());
            eager_stream_redraw && needs_redraw
        }
        ServerEvent::TextReplace { text } => {
            app.streaming.response_output.replace_text(&text);
            let ops = app.stream_buffer.flush();
            app.apply_stream_ops(ops);
            app.replace_streaming_text(text);
            app.resume_streaming_tps();
            true
        }
        ServerEvent::TextSuffixReplace { old_text, new_text } => {
            // Flush paced deltas first, otherwise they would append the old
            // marker again. Preserve retained reasoning and earlier messages.
            let ops = app.stream_buffer.flush();
            app.apply_stream_ops(ops);
            let mut corrected = app.streaming.streaming_text.clone();
            if crate::message::replace_text_suffix(&mut corrected, &old_text, &new_text).is_some() {
                app.replace_streaming_text(corrected);
            }
            true
        }
        ServerEvent::ReasoningDelta { text } => {
            app.note_output_for_cost(&text);
            // Reasoning streams live (dim+italic) before the answer, paced through
            // the same segment-aware StreamBuffer as normal text so provider
            // bursts trickle in smoothly and ordering is preserved without
            // flushing the backlog.
            // Surface active reasoning in the status line. The server emits a
            // `ConnectionPhase::Streaming` when reasoning starts (to kick off the
            // client TPS timer), so the status arrives here as `Streaming`; flip it
            // to `Thinking` while reasoning deltas flow. The next `TextDelta` moves
            // it back to `Streaming`.
            app.stream_message_ended = false;
            if !matches!(app.status, ProcessingStatus::RunningTool(_)) {
                let thinking_start = *app.thinking_start.get_or_insert_with(Instant::now);
                if !matches!(app.status, ProcessingStatus::Thinking(_)) {
                    app.status = ProcessingStatus::Thinking(thinking_start);
                }
            }
            app.resume_streaming_tps();
            // The server always streams reasoning; whether to *render* it is
            // this client's choice (mirroring the local-turn path, which gates
            // on the same config). Hidden reasoning still drives the status
            // line and stall-guard activity above.
            if crate::config::config().display.reasoning_enabled() {
                let ops = app.stream_buffer.push_reasoning(&text);
                app.apply_stream_ops(ops);
            }
            app.last_stream_activity = Some(Instant::now());
            eager_stream_redraw
        }
        ServerEvent::ReasoningDone { .. } => {
            app.thinking_start = None;
            // Queue the region close behind any still-buffered reasoning so it
            // lands exactly after the final reasoning character reveals.
            let ops = app.stream_buffer.push_close_reasoning();
            app.apply_stream_ops(ops);
            eager_stream_redraw
        }
        ServerEvent::ToolStart { id, name } => {
            app.streaming.response_output.tool();
            app.usage_reset.openai_quota_rejected = false;
            // Tool-call JSON is provider-generated output and is included in output-token
            // usage. Keep the TPS timer running until the server reports ToolExec; actual
            // tool execution time is excluded after that point.
            app.resume_streaming_tps();
            app.clear_active_experimental_feature_notice();
            remote.handle_tool_start(&id, &name);
            app.commit_pending_streaming_assistant_message();
            if matches!(name.as_str(), "memory") {
                crate::memory::set_state(crate::tui::info_widget::MemoryState::Embedding);
            }
            app.status = ProcessingStatus::RunningTool(name.clone());
            app.streaming_tool_calls.push(ToolCall {
                id,
                name,
                input: serde_json::Value::Null,
                intent: None,
                thought_signature: None,
            });
            eager_stream_redraw
        }
        ServerEvent::ToolInput { id, delta } => {
            app.note_output_for_cost(&delta);
            remote.handle_tool_input(id.as_deref(), &delta);
            if let Some(id) = id.as_deref() {
                let input = remote.get_tool_input(id);
                if !input.is_null()
                    && let Some(tc) = app.streaming_tool_calls.iter_mut().find(|tc| tc.id == id)
                {
                    tc.input = input;
                    tc.refresh_intent_from_input();
                }
            }
            false
        }
        ServerEvent::ToolExec { id, name } => {
            // A reconnect can resume during execution, without replaying the
            // ToolStart event that normally marks this response as tool work.
            app.streaming.response_output.tool();
            // Provider output generation for this tool call is complete, but final usage
            // snapshots often arrive later. Keep collecting deltas while excluding tool
            // runtime from the elapsed TPS denominator.
            app.pause_streaming_tps(true);
            let parsed_input = remote.get_tool_input(&id);
            let tool_call = ToolCall {
                id: id.clone(),
                name: name.clone(),
                input: parsed_input.clone(),
                intent: ToolCall::intent_from_input(&parsed_input),
                thought_signature: None,
            };
            app.note_tool_exec_features(&tool_call);
            if let Some(tc) = app.streaming_tool_calls.iter_mut().find(|tc| tc.id == id) {
                tc.input = parsed_input;
                tc.refresh_intent_from_input();
            }
            remote.handle_tool_exec(&id, &name);
            // ToolExec is authoritative: a late phase event must not leave long tools looking post-response.
            app.status = ProcessingStatus::RunningTool(name.clone());
            app.observe_tool_call(&tool_call);
            eager_stream_redraw
                || app.side_panel.focused_page_id.as_deref()
                    == Some(app_mod::observe::OBSERVE_PAGE_ID)
        }
        ServerEvent::ToolDone {
            id,
            name,
            output,
            error,
        } => crate::tui::app::remote::server_event_handlers::handle_tool_done(
            app, remote, id, name, output, error,
        ),
        ServerEvent::GeneratedImage {
            id,
            path,
            metadata_path,
            output_format,
            revised_prompt,
        } => crate::tui::app::remote::server_event_handlers::handle_generated_image(
            app,
            id,
            path,
            metadata_path,
            output_format,
            revised_prompt,
        ),
        ServerEvent::BatchProgress { progress } => {
            app.batch_progress = Some(progress);
            false
        }
        ServerEvent::KvCacheMiss {
            reason,
            missed_tokens,
            message,
            ..
        } => handle_kv_cache_miss(
            app,
            &reason,
            missed_tokens,
            message,
            crate::config::config().features.kv_cache_miss_notices,
        ),

        _ => false,
    }
}
