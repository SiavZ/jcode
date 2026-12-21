// Purpose: Expose App state through the terminal renderer’s TuiState interface.
// Invariants: Delegate derived views to their domain readers and preserve borrowed data and selection semantics.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-base/src/auth/active_method.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/prompt/guidance.rs
// ├── crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// ├── crates/jcode-provider-core/src/tasks.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-messages/src/anchor.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-usage-overlay/src/lib.rs
// ├── crates/jcode-tui-workspace/src/workspace_map.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commit_log.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/dictation.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/swarm_panel_key_tests.rs
// ├── crates/jcode-tui/src/tui/app/swarm_terminal_command.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_activity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context_cache_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_inline_swarm.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_inline_swarm_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_session.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_snapshot_policy.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-tui/src/tui/app/voice_input/preview.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/sync_wait_ratio.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image.rs
// └── external: ratatui [runtime]
#[path = "tui_state_snapshot_policy.rs"]
mod snapshot_policy;
use snapshot_policy::{reusable_context_snapshot, startup_usage_slot_pending};

use super::*;
#[path = "tui_state_widget_usage.rs"]
mod widget_usage;

use std::cell::RefCell;
use std::time::Duration;

const CONTEXT_SNAPSHOT_TTL: Duration = Duration::from_millis(250);

#[path = "tui_state_identity.rs"]
mod identity;
#[path = "tui_state_remote_identity.rs"]
mod remote_identity;
use identity::*;
#[path = "swarm_terminal_command.rs"]
mod swarm_terminal_command;
use swarm_terminal_command::swarm_agent_terminal_command;
#[path = "tui_state_panel.rs"]
mod panel;
pub(crate) use panel::SwarmPanelView;
#[cfg(test)]
use panel::{
    SwarmPanelAction, spawn_swarm_agent_window_with_launchers, swarm_agent_shortcut_index,
    swarm_panel_action_for_key, swarm_popout_launch_context,
};
#[path = "tui_state_inline_swarm.rs"]
mod inline_swarm;

#[cfg(test)]
#[path = "tui_state_context_cache_tests.rs"]
mod context_cache_tests;

#[cfg(test)]
#[path = "tui_state_sidebar_usage_tests.rs"]
mod sidebar_usage_tests;

#[cfg(test)]
#[path = "swarm_panel_key_tests.rs"]
mod swarm_panel_key_tests;

#[cfg(test)]
#[path = "tui_state_inline_swarm_tests.rs"]
mod inline_swarm_subtree_tests;
pub(crate) use inline_swarm::filter_inline_swarm_subtree;
#[cfg(test)]
use inline_swarm::has_inline_swarm_descendants;
#[path = "tui_state_activity.rs"]
mod activity;
#[path = "tui_state_context.rs"]
mod context;
#[path = "tui_state_presentation.rs"]
mod presentation;
#[path = "tui_state_session.rs"]
mod session;
#[path = "tui_state_widget.rs"]
mod widget;

// The trait has one implementation. Keep the read-only projections together and
// leave calculations with the state they describe.
macro_rules! state_readers {
    ($this:ident; $($name:ident -> $ty:ty => $value:expr;)+) => {
        $(fn $name(&$this) -> $ty { $value })+
    };
}

impl crate::tui::TuiState for App {
    state_readers! {
        self;
        remote_machine -> Option<String> => self.view_remote_machine();
        hibernation_frame -> Option<&ratatui::buffer::Buffer> => self.idle_hibernation.frame.as_ref();
        hibernation_notice -> Option<&str> => self.view_hibernation_notice();
        display_messages -> &[DisplayMessage] => &self.display_messages;
        display_user_message_count -> usize => self.display_user_message_count;
        compacted_hidden_user_prompts -> usize => self.compacted_history_lazy.hidden_user_prompts;
        has_display_edit_tool_messages -> bool => self.display_edit_tool_message_count > 0;
        side_pane_images -> Vec<crate::session::RenderedImage> => self.view_side_pane_images();
        side_pane_images_signature -> (usize, u64) => self.view_side_pane_images_signature();
        display_messages_version -> u64 => self.display_messages_version;
        streaming_text -> &str => &self.streaming.streaming_text;
        streaming_text_hash -> u64 => self.streaming.text_hash();
        pinned_todos_payload -> Option<&str> => self.pinned_todos_payload_ref();
        pinned_todos_expanded -> bool => self.pinned_todos_expanded;
        justrust_status -> Option<&crate::tui::justrust_status::StatusRow> => self.justrust_status.row();
        plan_balance_row -> Option<&str> => self.pinned_plan_balance_row.as_deref();
        sync_wait_ratio_row -> Option<&crate::tui::sync_wait_ratio::SyncWaitRow> => self.sync_wait_ratio.row();
        background_task_rows -> &[crate::tui::BackgroundTaskRow] => self.background_task_rows_ref();
        login_input_hint -> Option<&'static str> => self.view_login_input_hint();
        login_input_is_secret -> bool => self.view_login_input_is_secret();
        input -> &str => &self.input;
        cursor_pos -> usize => self.cursor_pos;
        is_processing -> bool => self.is_processing || self.pending_queued_dispatch || self.split_launch_in_flight();
        queued_messages -> &[String] => &self.queued_messages;
        queued_commands -> &[String] => &self.queued_commands;
        interleave_message -> Option<&str> => self.interleave_message.as_deref();
        pending_soft_interrupts -> &[String] => &self.pending_soft_interrupts;
        scroll_offset -> usize => self.scroll_offset;
        auto_scroll_paused -> bool => self.auto_scroll_paused;
        terminal_clear_collapsed -> bool => self.terminal_clear_collapsed();
        pending_resize_anchor -> Option<jcode_tui_messages::ContentPos> => self.pending_resize_anchor.map(|pending| pending.target);
        pending_history_anchor_lines_from_bottom -> Option<usize> => self.pending_history_anchor .map(|anchor| anchor.lines_from_bottom);
        copy_selection_edge_autoscroll_active -> bool => self.copy_selection_edge_autoscroll.is_some() && self.copy_selection_dragging;
        provider_name -> String => self.view_provider_name();
        provider_model -> String => self.view_provider_model();
        upstream_provider -> Option<String> => self.upstream_provider.clone();
        connection_type -> Option<String> => self.connection_type.clone();
        status_detail -> Option<String> => self.status_detail.clone();
        mcp_servers -> Vec<(String, usize)> => self.mcp_server_names.clone();
        available_skills -> Vec<String> => self.view_available_skills();
        streaming_tokens -> (u64, u64) => self.view_streaming_tokens();
        streaming_cache_tokens -> (Option<u64>, Option<u64>) => self.view_streaming_cache_tokens();
        output_tps -> Option<f32> => self.view_output_tps();
        streaming_tool_calls -> Vec<ToolCall> => self.streaming_tool_calls.clone();
        elapsed -> Option<std::time::Duration> => self.view_elapsed();
        status -> ProcessingStatus => self.view_status();
        connection_phase_elapsed -> Option<std::time::Duration> => self.view_connection_phase_elapsed();
        command_suggestions -> Vec<(String, &'static str)> => App::command_suggestions(self);
        command_suggestion_selected -> usize => self.command_suggestion_selected;
        prompt_history_search -> Option<crate::tui::PromptHistorySearchView> => self.prompt_history_search_view();
        active_skill -> Option<String> => self.active_skill.clone();
        subagent_status -> Option<String> => self.subagent_status.clone();
        batch_progress -> Option<crate::bus::BatchProgress> => self.batch_progress.clone();
        time_since_activity -> Option<std::time::Duration> => self.view_time_since_activity();
        time_since_last_response -> Option<std::time::Duration> => self.last_response_at .and_then(|ts| std::time::SystemTime::now().duration_since(ts).ok());
        client_focused -> bool => App::client_focused(self);
        time_since_user_interaction -> Option<std::time::Duration> => self.last_user_interaction.map(|at| at.elapsed());
        stream_message_ended -> bool => self.stream_message_ended;
        has_pending_mouse_scroll_animation -> bool => self.mouse_scroll_queue != 0;
        stream_reveal_pending -> bool => !self.stream_buffer.is_empty();
        session_compaction_count -> usize => self.view_session_compaction_count();
        is_remote_mode -> bool => self.is_remote;
        is_canary -> bool => self.view_is_canary();
        is_replay -> bool => self.is_replay;
        diff_mode -> crate::config::DiffDisplayMode => self.diff_mode;
        current_session_id -> Option<String> => self.view_current_session_id();
        session_display_name -> Option<String> => self.view_session_display_name();
        server_display_name -> Option<String> => self.view_server_display_name();
        server_display_icon -> Option<String> => self.view_server_display_icon();
        server_display_version -> Option<String> => self.view_server_display_version();
        server_sessions -> Vec<String> => self.remote_sessions.clone();
        connected_clients -> Option<usize> => self.remote_client_count;
        jarvis_transcript -> Option<&std::collections::VecDeque<crate::tui::JarvisCaption>> => Some(self.jarvis_listener.captions());
        voice_input_status -> Option<(bool, String)> => self.voice_input_status_line();
        voice_composer_preview -> Option<crate::tui::VoiceComposerPreview> => self.voice_composer_preview_state();
        status_notice -> Option<String> => self.view_status_notice();
        learn_hint -> Option<String> => self.view_learn_hint();
        hotkey_feedback -> Option<String> => self.view_hotkey_feedback();
        active_experimental_feature_notice -> Option<String> => self.active_experimental_feature_notice.clone();
        remote_startup_phase_active -> bool => self.remote_startup_phase.is_some();
        dictation_key_label -> Option<String> => self.dictation_key_label().map(|s| s.to_string());
        jump_to_bottom_key_label -> Option<String> => self.scroll_keys.to_bottom_label();
        animation_elapsed -> f32 => self.view_animation_elapsed();
        rate_limit_remaining -> Option<Duration> => self.view_rate_limit_remaining();
        queue_mode -> bool => self.queue_mode;
        next_prompt_new_session_armed -> bool => self.route_next_prompt_to_new_session;
        has_stashed_input -> bool => self.stashed_input.is_some();
        context_snapshot -> crate::tui::ContextSnapshot => self.view_context_snapshot();
        context_info -> crate::prompt::ContextInfo => self.context_snapshot().info.unwrap_or_default();
        context_limit -> Option<usize> => Some(self.context_limit as usize);
        client_update_available -> bool => self.view_client_update_available();
        server_update_available -> Option<bool> => self.view_server_update_available();
        info_widget_data -> crate::tui::info_widget::InfoWidgetData => self.view_info_widget_data();
        workspace_mode_enabled -> bool => self.workspace_client.is_enabled();
        workspace_map_rows -> Vec<crate::tui::workspace_map::VisibleWorkspaceRow> => self.view_workspace_map_rows();
        workspace_animation_tick -> u64 => self.app_started.elapsed().as_millis() as u64 / 180;
        streaming_markdown_stable_prefix -> (u64, usize) => self.streaming_md_renderer.borrow().stable_prefix();
        centered_mode -> bool => self.centered;
        auth_status -> crate::auth::AuthStatus => self.view_auth_status();
        startup_oauth_account_label -> Option<String> => self.view_startup_oauth_account_label();
        diagram_mode -> crate::config::DiagramDisplayMode => self.diagram_mode;
        inline_swarm_gallery_active -> bool => self.view_inline_swarm_gallery_active();
        has_inline_swarm_members -> bool => self.view_has_inline_swarm_members();
        inline_swarm_members -> Vec<crate::protocol::SwarmMemberStatus> => self.view_inline_swarm_members();
        native_tasks -> &[jcode_provider_core::ProviderTask] => &self.task_stop.native_tasks;
        swarm_members_for_transcript -> Vec<crate::protocol::SwarmMemberStatus> => self.view_swarm_members_for_transcript();
        swarm_panel_selected -> usize => self.view_swarm_panel_selected();
        swarm_panel_focused -> bool => self.swarm_panel_focused;
        task_pill_selected -> bool => self.task_pill_selected && self.task_pill_selectable();
        swarm_panel_full_page -> bool => self.swarm_panel_full_page && self.inline_swarm_gallery_active();
        diagram_focus -> bool => self.diagram_focus;
        diagram_index -> usize => self.diagram_index;
        diagram_scroll -> (i32, i32) => (self.diagram_scroll_x, self.diagram_scroll_y);
        diagram_pane_ratio -> u8 => self.animated_diagram_pane_ratio();
        diagram_pane_ratio_user_adjusted -> bool => self.diagram_pane_ratio_user_adjusted;
        diagram_pane_animating -> bool => self.diagram_pane_anim_start .map(|s| s.elapsed().as_secs_f32() < Self::DIAGRAM_PANE_ANIM_DURATION) .unwrap_or(false);
        diagram_pane_enabled -> bool => self.diagram_pane_enabled;
        diagram_pane_position -> crate::config::DiagramPanePosition => self.diagram_pane_position;
        diagram_zoom -> u8 => self.diagram_zoom;
        diff_pane_scroll -> usize => self.diff_pane_scroll;
        diff_pane_scroll_x -> i32 => self.diff_pane_scroll_x;
        side_panel_image_zoom_percent -> u8 => self.side_panel_image_zoom_percent;
        panel_image_preview -> Option<u64> => self.panel_image_preview;
        diff_pane_focus -> bool => self.diff_pane_focus;
        side_panel -> &crate::side_panel::SidePanelSnapshot => &self.side_panel;
        side_panel_fullscreen -> bool => self.side_panel_fullscreen;
        pin_images -> bool => self.pin_images && !self.side_panel_user_hidden;
        inline_images_visible -> bool => self.inline_images_visible;
        expanded_images_version -> u64 => self.expanded_images_version;
        pinned_images_auto_hide_remaining_secs -> Option<u64> => self.view_pinned_images_auto_hide_remaining_secs();
        chat_native_scrollbar -> bool => self.chat_native_scrollbar;
        side_panel_native_scrollbar -> bool => self.side_panel_native_scrollbar;
        inline_interactive_state -> Option<&crate::tui::InlineInteractiveState> => self.inline_interactive_state.as_ref();
        inline_view_state -> Option<&crate::tui::InlineViewState> => self.inline_view_state.as_ref();
        changelog_scroll -> Option<usize> => self.changelog_scroll;
        help_scroll -> Option<usize> => self.help_scroll;
        model_status_overlay -> Option<(usize, &str)> => self.model_status_scroll .map(|scroll| (scroll, self.model_status_content.as_str()));
        commit_log_overlay -> Option<&crate::tui::app::CommitLogOverlay> => self.commit_log_overlay.as_ref();
        login_picker_overlay -> Option<&RefCell<crate::tui::login_picker::LoginPicker>> => self.login_picker_overlay.as_ref();
        dialog -> Option<&crate::tui::dialog::Dialog> => self.dialog.as_ref();
        usage_overlay -> Option<&RefCell<crate::tui::usage_overlay::UsageOverlay>> => self.usage_overlay.as_ref();
        working_dir -> Option<String> => self.session.working_dir.clone();
        git_branch -> Option<String> => self.view_git_branch();
        now_millis -> u64 => self.app_started.elapsed().as_millis() as u64;
        copy_badge_ui -> crate::tui::CopyBadgeUiState => self.copy_badge_ui.clone();
        copy_selection_mode -> bool => self.copy_selection_mode;
        copy_selection_range -> Option<crate::tui::CopySelectionRange> => self.normalized_copy_selection();
        input_selection_range -> Option<(usize, usize)> => self.input_selection();
        input_drag_scroll_offset -> Option<usize> => self.copy_selection_dragging .then_some(self.input_selection_scroll) .flatten();
        copy_selection_status -> Option<crate::tui::CopySelectionStatus> => self.view_copy_selection_status();
        onboarding_preview_mode -> bool => self.onboarding_preview_mode;
        onboarding_welcome_active -> bool => App::onboarding_welcome_active(self);
        onboarding_welcome_kind -> crate::tui::OnboardingWelcomeKind => App::onboarding_welcome_kind(self);
        suggestion_prompts -> Vec<(String, String)> => self.view_suggestion_prompts();
        cache_ttl_status -> Option<crate::tui::CacheTtlInfo> => self.view_cache_ttl_status();
    }

    fn input_image_attached(&self, number: usize) -> bool {
        self.input_has_attachment("image", number)
    }

    fn input_has_attachment(&self, kind: &str, number: usize) -> bool {
        number
            .checked_sub(1)
            .and_then(|index| self.pending_images.get(index))
            .is_some_and(|(media_type, data)| {
                !media_type.is_empty()
                    && !data.is_empty()
                    && crate::tui::attachment::kind(media_type) == kind
            })
    }

    fn has_live_todo_worker(&self) -> bool {
        self.live_todo_worker_session.as_deref().is_some_and(|id| {
            Some(id)
                == self
                    .active_client_session_id()
                    .or(self.resume_session_id.as_deref())
                && (self.pinned_todos_payload.is_some() || self.latest_todo_card_index().is_some())
        })
    }

    fn replay_snapshot(&self) -> Option<&super::ReplayFacts> {
        self.replay_facts().filter(|f| self.is_replay && f.snapshot)
    }

    fn serving_route(&self) -> Option<(&str, &str, Option<jcode_provider_core::ServingAuth>)> {
        let route = self.serving_route.as_ref()?;
        Some((&route.provider, &route.model, route.auth_method))
    }

    fn confirmed_serverless_account_key(&self) -> Option<String> {
        use jcode_provider_core::ResolvedCredential;
        if self.is_replay || !self.is_serverless_session() {
            return None;
        }
        if !self.is_remote {
            return self.provider.serving_account_key();
        }
        if !self.remote_serverless_account_confirmed {
            return None;
        }
        let family = self.hosted_family(self.remote_provider_model.as_deref())?;
        match (family, self.remote_resolved_credential?) {
            ("openai", ResolvedCredential::ApiKey) => Some("openai-api".into()),
            ("claude", ResolvedCredential::ApiKey) => Some("anthropic-api".into()),
            ("openai" | "claude", ResolvedCredential::Oauth) => {
                Some(crate::auth::account_pool::account_key(
                    family,
                    Some(&self.startup_oauth_account_label()?),
                ))
            }
            _ => None,
        }
    }

    fn advance_command_suggestions_epoch(&self) {
        App::advance_command_suggestions_epoch(self)
    }

    fn update_cost(&mut self) {
        self.update_cost_impl()
    }

    fn total_session_tokens(&self) -> Option<(u64, u64)> {
        let totals = self.checked_session_tokens()?;
        (!self.cost.tokens_partial()
            && (self.remote_total_tokens.is_some()
                || self.cost.observed_tokens
                || totals != (0, 0)))
            .then_some(totals)
    }

    fn reset_hint_visible(&self, key: &str) -> bool {
        let mut seen = self.reset_hint_seen.borrow_mut();
        let now = Instant::now();
        if seen.as_ref().is_none_or(|(previous, _)| previous != key) {
            *seen = Some((key.to_owned(), now));
        }
        seen.as_ref()
            .is_some_and(|(_, shown)| now.duration_since(*shown) < Duration::from_secs(15))
    }

    fn render_streaming_markdown(&self, width: usize) -> Vec<ratatui::text::Line<'static>> {
        let mut renderer = self.streaming_md_renderer.borrow_mut();
        renderer.set_width(Some(width));
        renderer.update(&self.streaming.streaming_text)
    }

    fn active_dual_credential(
        &self,
        provider: jcode_provider_core::ActiveProvider,
    ) -> Option<crate::auth::ActiveCredential> {
        if self.is_replay {
            return None;
        }
        // Reuse the same resolution the info widget uses so the header tag and
        // the widget's auth line can never disagree.
        let route = self.widget_route_info(None);
        self.dual_credential_active(route, provider)
    }

    fn image_expand_level(
        &self,
        image_id: u64,
    ) -> crate::tui::ui::inline_image_ui::ImageExpandLevel {
        self.expanded_images
            .get(&image_id)
            .copied()
            .unwrap_or_default()
    }

    fn session_picker_overlay(
        &self,
    ) -> Option<&RefCell<crate::tui::session_picker::SessionPicker>> {
        self.session_picker_overlay.as_ref()
    }

    fn account_picker_overlay(
        &self,
    ) -> Option<&RefCell<crate::tui::account_picker::AccountPicker>> {
        self.account_picker_overlay.as_ref()
    }
}
