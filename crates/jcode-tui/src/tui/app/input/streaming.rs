// Purpose: Manage streaming buffers, rollback, usage deltas and offscreen reasoning cleanup.
// Invariants: Invalidate partial reasoning offsets when replacing text and avoid counting a token delta twice.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_transcript.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// └── crates/jcode-tui/src/tui/ui.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/debug/scroll_state.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/latency.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/scroll.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/progress.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/runtime_command_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/usage.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests/rejections.rs
// ├── crates/jcode-tui/src/tui/app/remote/watchdog.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/reasoning_region/reasoning_anchors.rs
// ├── crates/jcode-tui/src/tui/app/tests/reasoning_region/reasoning_integrity.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/streaming_rate.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// └── crates/jcode-tui/src/tui/app/turn/response.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn insert_thought_line(&mut self, line: String) {
        if self.thought_line_inserted || line.is_empty() {
            return;
        }
        self.thought_line_inserted = true;
        let mut prefix = line;
        if !prefix.ends_with('\n') {
            prefix.push('\n');
        }
        prefix.push('\n');
        if self.streaming.streaming_text.is_empty() {
            self.replace_streaming_text(prefix);
        } else {
            self.replace_streaming_text(format!("{}{}", prefix, self.streaming.streaming_text));
        }
    }

    /// Garbage-collect *stale* reasoning traces (every anchored trace except
    /// the most recent one) that are provably above the tail-following
    /// viewport, so their removal causes zero visible motion. Keeps `current`
    /// mode meaning "the current thought": old thoughts dissolve once they
    /// scroll out of view instead of accumulating across a long agentic turn.
    /// Skipped entirely while the user has scrolled up (their reading position
    /// must not shift).
    pub(in crate::tui::app) fn gc_offscreen_reasoning_traces(&mut self) -> bool {
        // Only the traces *before* the most recent one are stale.
        if self.turn_reasoning_traces.len() < 2 {
            return false;
        }
        if self.auto_scroll_paused {
            // User is reading history; never remove anything they might see.
            return false;
        }
        let total = crate::tui::ui::last_total_wrapped_lines();
        let viewport = crate::tui::ui::last_layout_snapshot()
            .map(|l| l.messages_area.height as usize)
            .unwrap_or(0);
        if total == 0 || viewport == 0 {
            return false;
        }
        // A trace anchored when the transcript was `at_anchor` lines tall sits
        // entirely above wrapped line `at_anchor`. While tail-following, the
        // viewport shows the last `viewport` lines, so once the transcript has
        // grown a full viewport past the anchor point (with margin for the
        // separator blank line), the trace cannot be on screen.
        let last = self.turn_reasoning_traces.len() - 1;
        let stale: Vec<usize> = self.turn_reasoning_traces[..last]
            .iter()
            .filter(|t| total.saturating_sub(t.wrapped_lines_at_anchor) > viewport + 2)
            .map(|t| t.display_index)
            .collect();
        if stale.is_empty() {
            return false;
        }
        let removed = self.remove_reasoning_trace_messages(stale.iter().copied());
        if removed > 0 {
            // Re-track surviving traces with adjusted display indices.
            self.turn_reasoning_traces.retain_mut(|t| {
                if stale.contains(&t.display_index) {
                    return false;
                }
                let shift = stale.iter().filter(|&&s| s < t.display_index).count();
                t.display_index -= shift;
                true
            });
            self.bump_display_messages_version();
            self.refresh_split_view_if_needed();
            return true;
        }
        false
    }

    /// Remove reasoning display messages at the given (pre-removal) indices.
    /// Returns how many were removed.
    pub(in crate::tui::app) fn remove_reasoning_trace_messages(
        &mut self,
        indices: impl Iterator<Item = usize>,
    ) -> usize {
        let mut sorted: Vec<usize> = indices.collect();
        sorted.sort_unstable();
        let mut removed = 0usize;
        for idx in sorted {
            let idx = idx.saturating_sub(removed);
            if idx < self.display_messages.len() && self.display_messages[idx].role == "reasoning" {
                self.display_messages.remove(idx);
                removed += 1;
            }
        }
        removed
    }

    /// In `current` reasoning display mode, reasoning is shown live but collapsed
    /// once the assistant commits a message or runs a tool. Strip any
    /// reasoning-marked lines (identified by [`REASONING_SENTINEL`]) from text
    /// about to be committed to the transcript. Other modes pass through.
    pub(in crate::tui::app) fn collapse_reasoning_for_commit(&self, content: String) -> String {
        if !matches!(
            crate::config::config().display.reasoning_display(),
            crate::config::ReasoningDisplayMode::Current
        ) {
            return content;
        }
        strip_reasoning_lines(&content)
    }

    pub(in crate::tui::app) fn replace_streaming_text(&mut self, text: String) {
        *self.streaming.streaming_text_mut() = text;
        // The live reasoning tail belonged to the *previous* buffer. Keeping its
        // byte length would make `strip_reasoning_partial_tail` slice at an
        // offset that has no relation to the new contents (and can land
        // mid-character, panicking). Reset the reasoning tail state with it.
        self.reasoning_partial_len = 0;
        self.reasoning_pending_line.clear();
        self.reasoning_streaming = false;
        self.reasoning_block_start = None;
        self.refresh_split_view_if_needed();
    }

    pub(in crate::tui::app) fn clear_streaming_render_state(&mut self) {
        self.streaming.streaming_text_mut().clear();
        self.stream_message_ended = false;
        self.deferred_stream_done_id = None;
        self.reasoning_streaming = false;
        self.reasoning_pending_line.clear();
        self.reasoning_partial_len = 0;
        // The stream (and any block offset into it) is gone.
        self.reasoning_block_start = None;
        self.refresh_split_view_if_needed();
        self.streaming_md_renderer.borrow_mut().reset();
        crate::tui::mermaid::clear_streaming_preview_diagram();
    }

    /// Reset provider-reported usage that belongs to a transcript being fully
    /// discarded. Render-only resets intentionally preserve these counters,
    /// so full session clears must call this separately.
    pub(in crate::tui::app) fn clear_live_usage_state(&mut self) {
        self.replace_usage_state(Default::default());
        self.streaming.response_output.reset();
        self.streaming.streaming_input_tokens = 0;
        self.streaming.streaming_output_tokens = 0;
        self.streaming.streaming_cache_read_tokens = None;
        self.streaming.streaming_cache_creation_tokens = None;
        self.streaming.streaming_context_stale = false;
        self.streaming.streaming_usage_call_reset_pending = false;
        self.kv_cache.current_api_usage_recorded = false;
    }

    /// Discard all client-side render state for the current streaming attempt:
    /// the live streaming buffer, in-progress tool calls, thinking-line state,
    /// and any assistant transcript messages that were already committed
    /// mid-attempt at tool-call boundaries.
    ///
    /// Used when the provider reports a `RetryRollback`: a transient transport
    /// fault interrupted the response mid-stream and the request is being
    /// replayed from the top, so everything from the aborted attempt must
    /// disappear or the replay would render duplicated output.
    pub(in crate::tui::app) fn rollback_streaming_attempt(&mut self) {
        self.rollback_usage_attempt();
        self.stream_buffer.clear();
        self.clear_streaming_render_state();
        self.streaming_tool_calls.clear();
        self.batch_progress = None;
        self.thought_line_inserted = false;
        self.thinking_prefix_emitted = false;
        self.thinking_buffer.clear();
        self.thinking_start = None;
        // Assistant text committed to the transcript during this attempt (a
        // ToolStart boundary commits the pending streamed text) must also go;
        // the retry re-streams the entire response. `push_display_message`
        // counts the trailing run of assistant messages and resets on any
        // user/tool/system fence, so this removes exactly the current
        // attempt's committed segments and never touches earlier turns.
        let to_remove = self.attempt_committed_assistant_messages;
        for _ in 0..to_remove {
            if self.display_messages.last().is_some_and(|m| {
                m.role == "assistant"
                    || super::super::state_ui_messages::is_attempt_provider_native_row(m)
            }) {
                let idx = self.display_messages.len() - 1;
                self.remove_display_message(idx);
            } else {
                break;
            }
        }
        self.attempt_committed_assistant_messages = 0;
    }

    pub(in crate::tui::app) fn take_streaming_text(&mut self) -> String {
        let content = std::mem::take(self.streaming.streaming_text_mut());
        self.stream_message_ended = false;
        self.deferred_stream_done_id = None;
        self.reasoning_streaming = false;
        self.reasoning_pending_line.clear();
        self.reasoning_partial_len = 0;
        self.reasoning_block_start = None;
        self.refresh_split_view_if_needed();
        self.streaming_md_renderer.borrow_mut().reset();
        crate::tui::mermaid::clear_streaming_preview_diagram();
        content
    }

    pub(in crate::tui::app) fn accumulate_streaming_output_tokens(
        &mut self,
        output_tokens: u64,
        call_output_tokens_seen: &mut u64,
    ) {
        // A cumulative provider snapshot replaces the preview.
        self.streaming.response_output.unreported_bytes = 0;
        let previous = std::mem::replace(call_output_tokens_seen, output_tokens);
        if self.streaming.streaming_tps_collect_output && !self.streaming.streaming_tps_incomplete {
            let call = &mut self.cost.remote_call;
            call.tps_timed = true;
            let (prior, hidden) = *call.tps_base.get_or_insert((
                self.streaming.streaming_total_output_tokens,
                if previous <= output_tokens {
                    previous
                } else {
                    0
                },
            ));
            let Some(total) = prior.checked_add(output_tokens.saturating_sub(hidden)) else {
                call.tps_overflow = true;
                return;
            };
            call.tps_overflow = false;
            if self.streaming.streaming_total_output_tokens != total {
                self.streaming.streaming_total_output_tokens = total;
                self.snapshot_streaming_tps();
            }
        }
    }
}
