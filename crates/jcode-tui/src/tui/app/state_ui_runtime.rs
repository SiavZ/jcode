// Purpose: Expose processing state, refresh session skills and navigate rendered prompt offsets.
// Invariants: Respect SSH skill ownership and request earlier history when prompt navigation reaches the loaded edge.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill/loading.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_candidates.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── crates/jcode-tui/src/tui/ui_prepare.rs
use super::*;
use crate::tui::ui;
#[path = "state_ui_runtime_turn_stats.rs"]
mod turn_stats;

impl App {
    pub(super) fn current_skills_snapshot(&self) -> std::sync::Arc<crate::skill::SkillRegistry> {
        if crate::tui::is_ssh_remote() {
            return self.skills.clone();
        }
        // Global skills from the shared registry plus this session's
        // project-local overlay, resolved fresh from the session working dir
        // (issue #457). The overlay never enters the shared registry.
        let global = self
            .registry
            .skills()
            .try_read()
            .map(|skills| std::sync::Arc::new(skills.clone()))
            .unwrap_or_else(|_| self.skills.clone());
        let working_dir = self
            .session
            .working_dir
            .as_deref()
            .map(std::path::Path::new);
        std::sync::Arc::new(crate::skill::SkillRegistry::effective_for_working_dir(
            &global,
            working_dir,
        ))
    }

    /// Re-read skills from disk for the active session working directory and
    /// sync the TUI-side registry snapshot.
    ///
    /// The agent-side `skill_manage reload_all` tool updates only the server
    /// process's `SkillRegistry`; the TUI keeps an independent copy that was
    /// otherwise refreshed only at startup or on a slash-command miss. Calling
    /// this before rendering `/skills` (and on demand elsewhere) keeps newly
    /// added skills visible without a session restart (issue #431).
    pub(super) fn refresh_skills_snapshot(&mut self) {
        if crate::tui::is_ssh_remote() {
            return;
        }
        // Only GLOBAL skills go into the shared registry and the cached
        // snapshot; the project-local overlay is composed per read in
        // `current_skills_snapshot` so it stays session-scoped (issue #457).
        if let Ok(reloaded) = crate::skill::SkillRegistry::load_global() {
            self.skills = std::sync::Arc::new(reloaded.clone());
            if let Ok(mut shared) = self.registry.skills().try_write() {
                *shared = reloaded;
            }
            self.invalidate_command_candidates_cache();
            // The header lists loaded skills; refresh it now rather than
            // waiting out the header cache TTL.
            crate::tui::ui::prepare::invalidate_header_prep_cache();
        }
    }

    pub fn cursor_pos(&self) -> usize {
        self.cursor_pos
    }

    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    pub fn is_processing(&self) -> bool {
        self.is_processing || self.pending_queued_dispatch || self.split_launch_in_flight()
    }

    /// Keep a power inhibitor held while a turn is processing/streaming so the
    /// machine does not idle-sleep mid-stream. No-op on unsupported platforms
    /// or when `[power].prevent_sleep_while_streaming` is disabled (#452).
    pub(super) fn sync_sleep_guard(&mut self) {
        let enabled = crate::config::config().power.prevent_sleep_while_streaming;
        self.power_inhibitor
            .set_active(enabled && self.is_processing());
    }

    pub fn streaming_text(&self) -> &str {
        &self.streaming.streaming_text
    }

    pub fn active_skill(&self) -> Option<&str> {
        self.active_skill.as_deref()
    }

    pub fn available_skills(&self) -> Vec<String> {
        let skills = self.current_skills_snapshot();
        skills.list().iter().map(|s| s.name.clone()).collect()
    }

    pub fn queued_count(&self) -> usize {
        self.queued_messages.len() + self.hidden_queued_system_messages.len()
    }

    pub fn queued_messages(&self) -> &[String] {
        &self.queued_messages
    }

    pub fn streaming_tokens(&self) -> (u64, u64) {
        if let Some((input, output)) = self.streaming.response_output.replay_preview {
            return (input.unwrap_or(0), output.unwrap_or(0));
        }
        if self.streaming.streaming_usage_call_reset_pending {
            return (0, 0);
        }
        (
            self.streaming.streaming_input_tokens,
            self.streaming.streaming_output_tokens,
        )
    }

    /// Get context usage as percentage
    pub fn context_usage_percent(&self) -> f64 {
        self.current_stream_context_tokens()
            .map(|tokens| (tokens as f64 / self.context_limit as f64) * 100.0)
            .unwrap_or(0.0)
    }

    /// Time since last streaming event (for detecting stale connections)
    pub fn time_since_activity(&self) -> Option<Duration> {
        if let Some(last_activity) = self.last_stream_activity {
            return Some(last_activity.elapsed());
        }
        if !self.display_messages.is_empty() && !self.is_processing {
            return Some(crate::tui::REDRAW_DEEP_IDLE_AFTER + Duration::from_secs(1));
        }
        Some(self.app_started.elapsed())
    }

    pub(super) fn split_launch_in_flight(&self) -> bool {
        self.is_remote
            && !self.is_processing
            && self
                .pending_split_started_at
                .is_some_and(|started_at| started_at.elapsed() < Duration::from_millis(350))
    }

    pub fn streaming_tool_calls(&self) -> &[ToolCall] {
        &self.streaming_tool_calls
    }

    pub fn status(&self) -> &ProcessingStatus {
        &self.status
    }

    pub fn subagent_status(&self) -> Option<&str> {
        self.subagent_status.as_deref()
    }

    pub fn elapsed(&self) -> Option<Duration> {
        if let Some(d) = self.replay_elapsed_override {
            return Some(d);
        }
        if self.is_processing()
            && let Some(elapsed) = self.visible_turn_elapsed()
        {
            return Some(elapsed);
        }
        self.split_launch_in_flight()
            .then(|| self.pending_split_started_at.map(|t| t.elapsed()))
            .flatten()
    }

    pub(super) fn display_turn_duration_secs(&self) -> Option<f32> {
        self.visible_turn_elapsed()
            .map(|elapsed| elapsed.as_secs_f32())
    }

    pub(super) fn clear_visible_turn_started(&mut self) {
        self.remember_terminal_title_work();
        self.visible_turn_started = None;
        self.poke_timing = Default::default();
    }

    pub fn provider_name(&self) -> &str {
        self.provider.name()
    }

    pub fn provider_model(&self) -> String {
        self.provider.model()
    }

    /// Get the upstream provider (e.g., which provider OpenRouter routed to)
    pub fn upstream_provider(&self) -> Option<&str> {
        self.upstream_provider.as_deref()
    }

    pub fn mcp_servers(&self) -> Vec<(String, usize)> {
        self.mcp_server_names.clone()
    }

    /// Wrapped row index where each user prompt starts, from the frame the
    /// renderer last drew.
    ///
    /// Prompt-jump used to read a separately maintained copy of these starts,
    /// but that copy was written from exactly this vector every frame, so it is
    /// the same data kept twice.
    fn prompt_row_starts(&self) -> Vec<usize> {
        crate::tui::ui::last_chat_frame()
            .map(|frame| frame.wrapped_user_prompt_starts.clone())
            .unwrap_or_default()
    }

    /// Scroll to the previous user prompt (scroll up - earlier in conversation)
    pub fn scroll_to_prev_prompt(&mut self) {
        let positions = self.prompt_row_starts();
        if positions.is_empty() {
            return;
        }
        // An explicit jump should win over a still-settling anchor.
        self.pending_history_anchor = None;
        self.pending_resize_anchor = None;

        let current = self.scroll_offset;

        // positions are in document order (top to bottom).
        // Find the last position that is strictly less than current (i.e. earlier/above).
        // If we're at the bottom (!auto_scroll_paused), treat current as past-the-end.
        if !self.auto_scroll_paused {
            // Jump to the most recent (last) prompt
            if let Some(&pos) = positions.last() {
                self.scroll_offset = pos;
                self.auto_scroll_paused = true;
            }
            return;
        }

        let mut target = None;
        for &pos in positions.iter().rev() {
            if pos < current {
                target = Some(pos);
                break;
            }
        }

        if let Some(pos) = target {
            self.scroll_offset = pos;
        } else {
            // No earlier prompt is loaded. If older compacted history exists,
            // pull it in (anchored) and jump to the very top so the next press
            // continues into the freshly loaded prompts instead of stalling.
            if self.compacted_history_has_remaining() {
                self.scroll_offset = 0;
                self.auto_scroll_paused = true;
                self.maybe_queue_compacted_history_load();
            }
        }
    }

    /// Scroll to the next user prompt (scroll down - later in conversation)
    pub fn scroll_to_next_prompt(&mut self) {
        let positions = self.prompt_row_starts();
        if positions.is_empty() || !self.auto_scroll_paused {
            return;
        }
        self.pending_history_anchor = None;
        self.pending_resize_anchor = None;

        let current = self.scroll_offset;

        // Find the first position strictly greater than current (i.e. later/below).
        for &pos in &positions {
            if pos > current {
                self.scroll_offset = pos;
                return;
            }
        }

        // No more prompts below - go to bottom
        self.follow_chat_bottom();
    }

    /// Scroll to Nth most-recent user prompt (1 = most recent, 2 = second most recent, etc.).
    /// Uses actual wrapped line positions from the last render frame for accurate placement,
    /// positioning the prompt at the top of the viewport.
    pub(super) fn scroll_to_recent_prompt_rank(&mut self, rank: usize) {
        let rank = rank.max(1);
        let positions = self.prompt_row_starts();
        let max_scroll = ui::last_max_scroll();

        if positions.is_empty() {
            return;
        }
        self.pending_history_anchor = None;
        self.pending_resize_anchor = None;

        // positions are in document order (top to bottom), we want most-recent first
        let target_idx = positions.len().saturating_sub(rank);
        let target_line = positions[target_idx];
        self.set_status_notice(format!(
            "Ctrl+{}: idx={}/{} line={} max={}",
            rank,
            target_idx,
            positions.len(),
            target_line,
            max_scroll
        ));
        self.scroll_offset = target_line;
        self.auto_scroll_paused = true;
    }

    pub(super) fn toggle_input_stash(&mut self) {
        if let Some(stashed) = self.stashed_input.take() {
            let current = self.take_input_draft();
            let was_empty = current.0.is_empty() && current.2.is_empty();
            self.restore_input_draft(stashed);
            if was_empty {
                self.set_status_notice("📋 Input restored from stash");
            } else {
                self.stashed_input = Some(current);
                self.set_status_notice("📋 Swapped input with stash");
            }
        } else if !self.input.is_empty() || !self.pending_images.is_empty() {
            self.stashed_input = Some(self.take_input_draft());
            self.set_status_notice("📋 Input stashed");
        } else {
            return;
        }
        self.reset_tab_completion();
        self.sync_model_picker_preview_from_input();
    }
}
