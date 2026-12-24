// Purpose: Answer every TuiState query from TestState fields, with quiet defaults for state the UI tests do not set.
// Invariants: Getters stay deterministic: no clock, disk or network reads, so repeated draws of one TestState match.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/test_state.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/prompt/guidance.rs
// ├── crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/tasks.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui-usage-overlay/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/sync_wait_ratio.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/geometry.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// └── external: ratatui [test]
use super::*;

impl crate::tui::TuiState for TestState {
    fn client_focused(&self) -> bool {
        !self.unfocused
    }
    fn justrust_status(&self) -> Option<&crate::tui::justrust_status::StatusRow> {
        self.justrust_status.as_ref()
    }
    fn sync_wait_ratio_row(&self) -> Option<&crate::tui::sync_wait_ratio::SyncWaitRow> {
        self.sync_wait_ratio_row.as_ref()
    }
    fn pinned_todos_payload(&self) -> Option<&str> {
        self.pinned_todos_payload.as_deref()
    }
    fn display_messages(&self) -> &[DisplayMessage] {
        &self.display_messages
    }
    fn display_user_message_count(&self) -> usize {
        self.display_messages
            .iter()
            .filter(|message| message.role == "user")
            .count()
    }
    fn compacted_hidden_user_prompts(&self) -> usize {
        self.compacted_hidden_user_prompts
    }
    fn has_display_edit_tool_messages(&self) -> bool {
        self.display_messages.iter().any(|message| {
            message
                .tool_data
                .as_ref()
                .map(|tool| tools_ui::is_edit_tool_name(&tool.name))
                .unwrap_or(false)
        })
    }
    fn side_pane_images(&self) -> Vec<crate::session::RenderedImage> {
        self.side_pane_images.clone()
    }
    fn image_expand_level(&self, _id: u64) -> crate::tui::ImageExpandLevel {
        self.image_expand_level.unwrap_or_default()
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

    fn dialog(&self) -> Option<&crate::tui::dialog::Dialog> {
        self.dialog.as_deref()
    }
    fn cursor_pos(&self) -> usize {
        self.cursor_pos
    }
    fn is_processing(&self) -> bool {
        !matches!(self.status, ProcessingStatus::Idle)
    }
    fn queued_messages(&self) -> &[String] {
        &self.queued_messages
    }
    fn interleave_message(&self) -> Option<&str> {
        self.interleave_message.as_deref()
    }
    fn pending_soft_interrupts(&self) -> &[String] {
        &self.pending_soft_interrupts
    }
    fn scroll_offset(&self) -> usize {
        self.scroll_top_line.unwrap_or(0)
    }
    fn auto_scroll_paused(&self) -> bool {
        self.scroll_top_line.is_some()
    }
    fn provider_name(&self) -> String {
        self.provider_name
            .clone()
            .unwrap_or_else(|| "mock".to_string())
    }
    fn provider_model(&self) -> String {
        self.provider_model
            .clone()
            .unwrap_or_else(|| "mock-model".to_string())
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
        self.streaming_tools.clone()
    }
    fn elapsed(&self) -> Option<Duration> {
        None
    }
    fn status(&self) -> ProcessingStatus {
        self.status.clone()
    }
    fn command_suggestions(&self) -> Vec<(String, &'static str)> {
        self.command_suggestions.clone()
    }
    fn active_skill(&self) -> Option<String> {
        self.active_skill.clone()
    }
    fn subagent_status(&self) -> Option<String> {
        None
    }
    fn batch_progress(&self) -> Option<crate::bus::BatchProgress> {
        self.batch_progress.clone()
    }
    fn time_since_activity(&self) -> Option<Duration> {
        self.time_since_activity
    }
    fn time_since_last_response(&self) -> Option<Duration> {
        self.time_since_last_response
    }
    fn stream_reveal_pending(&self) -> bool {
        self.stream_reveal_pending.unwrap_or(true)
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
    fn diff_mode(&self) -> crate::config::DiffDisplayMode {
        self.diff_mode_override
            .unwrap_or(crate::config::DiffDisplayMode::Inline)
    }
    fn current_session_id(&self) -> Option<String> {
        None
    }
    fn session_display_name(&self) -> Option<String> {
        None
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
        self.status_notice.clone()
    }
    fn time_since_user_interaction(&self) -> Option<Duration> {
        self.time_since_user_interaction
    }
    fn inline_swarm_gallery_active(&self) -> bool {
        !self.swarm_members.is_empty()
    }
    fn inline_swarm_members(&self) -> Vec<crate::protocol::SwarmMemberStatus> {
        self.swarm_members.clone()
    }
    fn native_tasks(&self) -> &[jcode_provider_core::ProviderTask] {
        &self.native_tasks
    }
    fn background_task_rows(&self) -> &[crate::tui::BackgroundTaskRow] {
        &self.background_task_rows
    }
    fn swarm_members_for_transcript(&self) -> Vec<crate::protocol::SwarmMemberStatus> {
        self.transcript_swarm_members
            .clone()
            .unwrap_or_else(|| self.swarm_members.clone())
    }
    fn swarm_panel_selected(&self) -> usize {
        self.swarm_panel_selected
    }
    fn swarm_panel_focused(&self) -> bool {
        self.swarm_panel_focused
    }
    fn swarm_panel_full_page(&self) -> bool {
        self.swarm_panel_full_page
    }
    fn remote_startup_phase_active(&self) -> bool {
        self.remote_startup_phase_active
    }
    fn dictation_key_label(&self) -> Option<String> {
        None
    }
    fn animation_elapsed(&self) -> f32 {
        self.anim_elapsed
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
    fn context_info(&self) -> crate::prompt::ContextInfo {
        Default::default()
    }
    fn context_limit(&self) -> Option<usize> {
        None
    }
    fn info_widget_overlays_enabled(&self) -> bool {
        !self.suppress_info_widgets
    }
    fn client_update_available(&self) -> bool {
        false
    }
    fn server_update_available(&self) -> Option<bool> {
        None
    }
    fn info_widget_data(&self) -> info_widget::InfoWidgetData {
        self.info_widget_data.clone()
    }
    fn render_streaming_markdown(&self, _width: usize) -> Vec<Line<'static>> {
        markdown::render_markdown_with_width(&self.streaming_text, Some(_width))
    }
    fn centered_mode(&self) -> bool {
        self.centered_mode
    }
    fn auth_status(&self) -> crate::auth::AuthStatus {
        self.auth.clone().unwrap_or_default()
    }
    fn update_cost(&mut self) {}
    fn diagram_mode(&self) -> crate::config::DiagramDisplayMode {
        Default::default()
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
        50
    }
    fn diagram_pane_ratio_user_adjusted(&self) -> bool {
        false
    }
    fn diagram_pane_animating(&self) -> bool {
        false
    }
    fn diagram_pane_enabled(&self) -> bool {
        false
    }
    fn diagram_pane_position(&self) -> crate::config::DiagramPanePosition {
        Default::default()
    }
    fn diagram_zoom(&self) -> u8 {
        100
    }
    fn diff_pane_scroll(&self) -> usize {
        0
    }
    fn diff_pane_scroll_x(&self) -> i32 {
        0
    }
    fn side_panel_image_zoom_percent(&self) -> u8 {
        100
    }
    fn diff_pane_focus(&self) -> bool {
        false
    }
    fn side_panel(&self) -> &crate::side_panel::SidePanelSnapshot {
        static EMPTY: std::sync::LazyLock<crate::side_panel::SidePanelSnapshot> =
            std::sync::LazyLock::new(crate::side_panel::SidePanelSnapshot::default);
        &EMPTY
    }
    fn pin_images(&self) -> bool {
        self.pin_images
    }
    fn inline_images_visible(&self) -> bool {
        self.inline_images_visible
    }
    fn inline_interactive_state(&self) -> Option<&crate::tui::InlineInteractiveState> {
        self.inline_interactive_state.as_ref()
    }
    fn inline_view_state(&self) -> Option<&crate::tui::InlineViewState> {
        self.inline_view_state.as_ref()
    }
    fn changelog_scroll(&self) -> Option<usize> {
        self.changelog_scroll
    }
    fn help_scroll(&self) -> Option<usize> {
        self.help_scroll
    }
    fn model_status_overlay(&self) -> Option<(usize, &str)> {
        None
    }
    fn session_picker_overlay(&self) -> Option<&std::cell::RefCell<session_picker::SessionPicker>> {
        self.session_picker.as_deref()
    }
    fn login_picker_overlay(
        &self,
    ) -> Option<&std::cell::RefCell<crate::tui::login_picker::LoginPicker>> {
        None
    }
    fn account_picker_overlay(
        &self,
    ) -> Option<&std::cell::RefCell<crate::tui::account_picker::AccountPicker>> {
        None
    }
    fn usage_overlay(
        &self,
    ) -> Option<&std::cell::RefCell<crate::tui::usage_overlay::UsageOverlay>> {
        None
    }
    fn working_dir(&self) -> Option<String> {
        self.working_dir.clone()
    }
    fn now_millis(&self) -> u64 {
        self.now_ms
    }
    fn copy_badge_ui(&self) -> crate::tui::CopyBadgeUiState {
        Default::default()
    }
    fn copy_selection_mode(&self) -> bool {
        false
    }
    fn copy_selection_range(&self) -> Option<crate::tui::CopySelectionRange> {
        None
    }
    fn copy_selection_status(&self) -> Option<crate::tui::CopySelectionStatus> {
        None
    }
    fn suggestion_prompts(&self) -> Vec<(String, String)> {
        self.suggestions.clone()
    }
    fn onboarding_preview_mode(&self) -> bool {
        self.onboarding_preview
    }
    fn cache_ttl_status(&self) -> Option<crate::tui::CacheTtlInfo> {
        self.cache_ttl_status.clone()
    }

    fn openai_reset_hint(&self) -> Option<String> {
        self.openai_reset_hint.map(str::to_owned)
    }
    fn chat_native_scrollbar(&self) -> bool {
        self.chat_native_scrollbar
    }
    fn side_panel_native_scrollbar(&self) -> bool {
        false
    }
}
