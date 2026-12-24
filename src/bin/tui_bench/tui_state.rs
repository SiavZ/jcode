// Purpose: Implement the TUI state trait for the benchmark state.
// Invariants: State that the benchmark does not model has a fixed value.
// Outbound module/file tree:
// src/bin/tui_bench/tui_state.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/account_picker.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/usage_overlay.rs
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// └── src/bin/tui_bench/bench_state.rs
use super::bench_state::BenchState;
use jcode::message::ToolCall;
use jcode::prompt::ContextInfo;
use jcode::tui::info_widget::InfoWidgetData;
use jcode::tui::{DisplayMessage, ProcessingStatus, TuiState};
use std::time::Duration;

fn is_edit_tool_name(name: &str) -> bool {
    matches!(
        name,
        "write"
            | "edit"
            | "multiedit"
            | "patch"
            | "apply_patch"
            | "Write"
            | "Edit"
            | "MultiEdit"
            | "Patch"
            | "ApplyPatch"
    )
}

impl TuiState for BenchState {
    fn display_messages(&self) -> &[DisplayMessage] {
        &self.messages
    }

    fn display_user_message_count(&self) -> usize {
        self.messages
            .iter()
            .filter(|message| message.role == "user")
            .count()
    }

    fn has_display_edit_tool_messages(&self) -> bool {
        self.messages.iter().any(|message| {
            message
                .tool_data
                .as_ref()
                .map(|tool| is_edit_tool_name(&tool.name))
                .unwrap_or(false)
        })
    }

    fn side_pane_images(&self) -> Vec<jcode::session::RenderedImage> {
        Vec::new()
    }

    fn display_messages_version(&self) -> u64 {
        self.messages_version
    }

    fn streaming_text(&self) -> &str {
        &self.streaming_text
    }

    fn input(&self) -> &str {
        &self.input
    }

    fn cursor_pos(&self) -> usize {
        self.cursor_pos
    }

    fn is_processing(&self) -> bool {
        self.is_processing
    }

    fn queued_messages(&self) -> &[String] {
        &self.queued_messages
    }

    fn interleave_message(&self) -> Option<&str> {
        None
    }

    fn pending_soft_interrupts(&self) -> &[String] {
        &[]
    }

    fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    fn auto_scroll_paused(&self) -> bool {
        false
    }

    fn provider_name(&self) -> String {
        self.provider_name.clone()
    }

    fn provider_model(&self) -> String {
        self.provider_model.clone()
    }

    fn upstream_provider(&self) -> Option<String> {
        None
    }

    fn connection_type(&self) -> Option<String> {
        None
    }

    fn status_detail(&self) -> Option<String> {
        None
    }

    fn mcp_servers(&self) -> Vec<(String, usize)> {
        Vec::new()
    }

    fn available_skills(&self) -> Vec<String> {
        Vec::new()
    }

    fn streaming_tokens(&self) -> (u64, u64) {
        (0, 0)
    }

    fn streaming_cache_tokens(&self) -> (Option<u64>, Option<u64>) {
        (None, None)
    }

    fn output_tps(&self) -> Option<f32> {
        None
    }

    fn streaming_tool_calls(&self) -> Vec<ToolCall> {
        Vec::new()
    }

    fn elapsed(&self) -> Option<Duration> {
        None
    }

    fn status(&self) -> ProcessingStatus {
        self.status.clone()
    }

    fn command_suggestions(&self) -> Vec<(String, &'static str)> {
        Vec::new()
    }

    fn active_skill(&self) -> Option<String> {
        None
    }

    fn subagent_status(&self) -> Option<String> {
        None
    }

    fn batch_progress(&self) -> Option<jcode::bus::BatchProgress> {
        None
    }

    fn time_since_activity(&self) -> Option<Duration> {
        None
    }

    fn total_session_tokens(&self) -> Option<(u64, u64)> {
        None
    }

    fn is_remote_mode(&self) -> bool {
        false
    }

    fn is_canary(&self) -> bool {
        false
    }

    fn is_replay(&self) -> bool {
        false
    }

    fn diff_mode(&self) -> jcode::config::DiffDisplayMode {
        self.diff_mode
    }

    fn current_session_id(&self) -> Option<String> {
        Some("bench".to_string())
    }

    fn session_display_name(&self) -> Option<String> {
        Some("bench".to_string())
    }

    fn server_display_name(&self) -> Option<String> {
        None
    }

    fn server_display_icon(&self) -> Option<String> {
        None
    }

    fn server_sessions(&self) -> Vec<String> {
        Vec::new()
    }

    fn connected_clients(&self) -> Option<usize> {
        None
    }

    fn status_notice(&self) -> Option<String> {
        None
    }

    fn remote_startup_phase_active(&self) -> bool {
        false
    }

    fn dictation_key_label(&self) -> Option<String> {
        None
    }

    fn animation_elapsed(&self) -> f32 {
        let elapsed = self.started_at.elapsed().as_secs_f32();
        if elapsed > 2.0 { 2.0 } else { elapsed }
    }

    fn rate_limit_remaining(&self) -> Option<Duration> {
        None
    }

    fn queue_mode(&self) -> bool {
        self.queue_mode
    }

    fn next_prompt_new_session_armed(&self) -> bool {
        false
    }

    fn has_stashed_input(&self) -> bool {
        false
    }

    fn context_info(&self) -> ContextInfo {
        self.context_info.clone()
    }

    fn context_limit(&self) -> Option<usize> {
        Some(jcode::provider::DEFAULT_CONTEXT_LIMIT)
    }

    fn client_update_available(&self) -> bool {
        false
    }

    fn server_update_available(&self) -> Option<bool> {
        None
    }

    fn info_widget_data(&self) -> InfoWidgetData {
        self.info_widget.clone()
    }

    fn update_cost(&mut self) {
        // Benchmark doesn't track cost
    }

    fn render_streaming_markdown(&self, width: usize) -> Vec<ratatui::text::Line<'static>> {
        // For benchmarks, just use the standard markdown renderer
        jcode::tui::markdown::render_markdown_with_width(&self.streaming_text, Some(width))
    }

    fn centered_mode(&self) -> bool {
        false
    }

    fn auth_status(&self) -> jcode::auth::AuthStatus {
        jcode::auth::AuthStatus::default()
    }

    fn diagram_mode(&self) -> jcode::config::DiagramDisplayMode {
        jcode::config::DiagramDisplayMode::Pinned
    }

    fn diagram_focus(&self) -> bool {
        false
    }

    fn diagram_index(&self) -> usize {
        0
    }

    fn diagram_scroll(&self) -> (i32, i32) {
        (0, 0)
    }

    fn diagram_pane_ratio(&self) -> u8 {
        40
    }

    fn diagram_pane_ratio_user_adjusted(&self) -> bool {
        false
    }

    fn diagram_pane_animating(&self) -> bool {
        false
    }

    fn diagram_pane_enabled(&self) -> bool {
        true
    }

    fn diagram_pane_position(&self) -> jcode::config::DiagramPanePosition {
        jcode::config::DiagramPanePosition::default()
    }

    fn diagram_zoom(&self) -> u8 {
        100
    }
    fn diff_pane_scroll(&self) -> usize {
        self.diff_pane_scroll
    }
    fn diff_pane_scroll_x(&self) -> i32 {
        self.diff_pane_scroll_x
    }
    fn side_panel_image_zoom_percent(&self) -> u8 {
        100
    }
    fn diff_pane_focus(&self) -> bool {
        self.diff_pane_focus
    }
    fn side_panel(&self) -> &jcode::side_panel::SidePanelSnapshot {
        &self.side_panel
    }
    fn pin_images(&self) -> bool {
        false
    }

    fn chat_native_scrollbar(&self) -> bool {
        jcode::config::config().display.native_scrollbars.chat
    }

    fn side_panel_native_scrollbar(&self) -> bool {
        jcode::config::config().display.native_scrollbars.side_panel
    }

    fn inline_interactive_state(&self) -> Option<&jcode::tui::InlineInteractiveState> {
        None
    }

    fn changelog_scroll(&self) -> Option<usize> {
        None
    }

    fn help_scroll(&self) -> Option<usize> {
        None
    }

    fn session_picker_overlay(
        &self,
    ) -> Option<&std::cell::RefCell<jcode::tui::session_picker::SessionPicker>> {
        None
    }

    fn login_picker_overlay(
        &self,
    ) -> Option<&std::cell::RefCell<jcode::tui::login_picker::LoginPicker>> {
        None
    }

    fn account_picker_overlay(
        &self,
    ) -> Option<&std::cell::RefCell<jcode::tui::account_picker::AccountPicker>> {
        None
    }

    fn usage_overlay(
        &self,
    ) -> Option<&std::cell::RefCell<jcode::tui::usage_overlay::UsageOverlay>> {
        None
    }

    fn working_dir(&self) -> Option<String> {
        None
    }

    fn now_millis(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    fn copy_badge_ui(&self) -> jcode::tui::CopyBadgeUiState {
        jcode::tui::CopyBadgeUiState::default()
    }

    fn copy_selection_mode(&self) -> bool {
        self.copy_selection_mode
    }

    fn copy_selection_range(&self) -> Option<jcode::tui::CopySelectionRange> {
        self.copy_selection_range
    }

    fn copy_selection_status(&self) -> Option<jcode::tui::CopySelectionStatus> {
        None
    }

    fn suggestion_prompts(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    fn cache_ttl_status(&self) -> Option<jcode::tui::CacheTtlInfo> {
        None
    }
}
