// Purpose: Declare widget, workspace, overlay and notification accessors on the shared renderer trait.
// Invariants: Keep default methods object safe and suppress local credit hints for SSH or active requests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui-workspace/src/workspace_map.rs
// ├── crates/jcode-tui/src/tui/account_picker.rs
// ├── crates/jcode-tui/src/tui/app/commit_log.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── crates/jcode-tui/src/tui/usage_overlay.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_yield.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/account_switch_retry.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/remote_live_status.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/interrupt_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/tier_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/connection_header.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/token_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/reload_input_state.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── crates/jcode-tui/src/tui/render_state.rs
// Keep the panel methods on TuiState so external implementations need no second trait.
macro_rules! panel_methods {
    () => {
        /// Whether floating information widgets should be drawn for this state.
        /// Implementations normally use the default; deterministic render fixtures
        /// can suppress overlays without mutating process-global widget settings.
        fn info_widget_overlays_enabled(&self) -> bool {
            true
        }
        /// Whether a newer client binary is available
        fn client_update_available(&self) -> bool;
        /// Whether a newer server binary is available (remote mode)
        fn server_update_available(&self) -> Option<bool>;
        /// Get info widget data (runtime, client count, etc.)
        fn info_widget_data(&self) -> info_widget::InfoWidgetData;

        /// Whether ↓ selected the footer's background tasks pill.
        fn task_pill_selected(&self) -> bool {
            false
        }
        /// Whether the inline swarm gallery band should be shown above the chat.
        /// Active when `agents.swarm_spawn_mode = inline` and the swarm has members.
        fn inline_swarm_gallery_active(&self) -> bool {
            false
        }
        /// Members to render in the inline swarm gallery band.
        fn inline_swarm_members(&self) -> Vec<crate::protocol::SwarmMemberStatus> {
            Vec::new()
        }
        /// Provider-owned agents shown with the worker list beneath the composer.
        fn native_tasks(&self) -> &[jcode_provider_core::ProviderTask] {
            &[]
        }
        /// Whether ownership-scoped gallery members exist, without requiring a list.
        fn has_inline_swarm_members(&self) -> bool {
            !self.inline_swarm_members().is_empty()
        }
        /// Members available for cards embedded beneath swarm spawn tool calls.
        ///
        /// This may be broader than `inline_swarm_members`: the gallery is scoped by
        /// the current ownership tree, while a transcript card can be matched safely
        /// using the exact spawned session ID recorded in the tool result.
        fn swarm_members_for_transcript(&self) -> Vec<crate::protocol::SwarmMemberStatus> {
            self.inline_swarm_members()
        }
        /// Selected agent index in the inline swarm panel (display order).
        fn swarm_panel_selected(&self) -> usize {
            0
        }
        /// Whether the inline swarm panel currently has keyboard focus.
        fn swarm_panel_focused(&self) -> bool {
            false
        }
        /// Whether the live swarm page currently replaces the transcript viewport.
        fn swarm_panel_full_page(&self) -> bool {
            false
        }

        // ---- Workspace ----
        /// Whether workspace mode is enabled for this client.
        fn workspace_mode_enabled(&self) -> bool {
            false
        }
        /// Visible Niri-style workspace rows for the workspace-map widget.
        fn workspace_map_rows(&self) -> Vec<workspace_map::VisibleWorkspaceRow> {
            Vec::new()
        }
        /// Animation tick used for lightweight workspace map animation.
        fn workspace_animation_tick(&self) -> u64 {
            0
        }
        /// Render streaming text using incremental markdown renderer
        /// This is more efficient than re-rendering on every frame
        fn render_streaming_markdown(&self, width: usize) -> Vec<Line<'static>>;
        /// `(generation, count)` of the leading lines of the last
        /// `render_streaming_markdown` result that are unchanged for as long as
        /// the generation is. `(0, 0)` when nothing is known to be stable.
        fn streaming_markdown_stable_prefix(&self) -> (u64, usize) {
            (0, 0)
        }
        /// Whether centered mode is enabled
        fn centered_mode(&self) -> bool;
        /// Authentication status for all supported providers
        fn auth_status(&self) -> crate::auth::AuthStatus;
        /// Update cost calculation based on token usage (for API-key providers)
        fn update_cost(&mut self);
        /// Diagram display mode (none/margin/pinned)
        // ---- Diagram pane ----
        fn diagram_mode(&self) -> crate::config::DiagramDisplayMode;
        /// Whether the diagram pane is focused (pinned mode)
        fn diagram_focus(&self) -> bool;
        /// Selected diagram index (pinned mode, most-recent = 0)
        fn diagram_index(&self) -> usize;
        /// Diagram scroll offsets in cells (x, y) when focused
        fn diagram_scroll(&self) -> (i32, i32);
        /// Diagram pane width ratio percentage
        fn diagram_pane_ratio(&self) -> u8;
        /// Whether the user has manually resized the diagram/side pane width.
        fn diagram_pane_ratio_user_adjusted(&self) -> bool;
        /// Whether the diagram pane ratio is currently animating
        fn diagram_pane_animating(&self) -> bool;
        /// Whether the pinned diagram pane is visible
        fn diagram_pane_enabled(&self) -> bool;
        /// Position of pinned diagram pane (side or top)
        fn diagram_pane_position(&self) -> crate::config::DiagramPanePosition;
        /// Diagram zoom percentage (100 = normal)
        fn diagram_zoom(&self) -> u8;
        /// Scroll offset for pinned diff pane (line index)
        // ---- Diff pane ----
        fn diff_pane_scroll(&self) -> usize;
        /// Horizontal pan offset for the shared right pane (side-panel diagrams)
        fn diff_pane_scroll_x(&self) -> i32;
        /// Zoom percentage for image widgets rendered inside the side panel.
        fn side_panel_image_zoom_percent(&self) -> u8;
        /// Image shown in the dismissible full-screen panel preview.
        fn panel_image_preview(&self) -> Option<u64> {
            None
        }
        /// Whether the pinned diff pane is focused
        fn diff_pane_focus(&self) -> bool;
        /// Session-scoped side panel state managed by the side_panel tool
        // ---- Side panel ----
        fn side_panel(&self) -> &crate::side_panel::SidePanelSnapshot;
        /// Whether the side panel replaces the transcript (fullscreen mode).
        fn side_panel_fullscreen(&self) -> bool {
            false
        }
        /// Whether to pin read images to a side pane
        fn pin_images(&self) -> bool;
        /// Whether inline transcript images render expanded. When false, each
        /// image collapses to a one-line label stub with a `show image` badge.
        /// Persisted across restarts/resume via UI preferences.
        fn inline_images_visible(&self) -> bool {
            true
        }
        /// Per-image inline expand level for `image_id` (Fit when never expanded).
        /// Cycled by clicking the per-image `expand` badge.
        fn image_expand_level(&self, _image_id: u64) -> ImageExpandLevel {
            ImageExpandLevel::Fit
        }
        /// Monotonic counter bumped whenever any image's expand level changes, so
        /// prepared-frame caches that embed anchored image geometry invalidate.
        fn expanded_images_version(&self) -> u64 {
            0
        }
        /// Remaining seconds before the pinned image side pane auto-hides.
        fn pinned_images_auto_hide_remaining_secs(&self) -> Option<u64> {
            None
        }
        /// Whether to show a native terminal scrollbar for the chat viewport
        fn chat_native_scrollbar(&self) -> bool;
        /// Whether to show a native terminal scrollbar for the side panel
        fn side_panel_native_scrollbar(&self) -> bool;
        /// Interactive inline UI state (picker-like flows shown above input)
        // ---- Inline ----
        fn inline_interactive_state(&self) -> Option<&InlineInteractiveState>;
        /// Passive inline UI state (informational views shown above input)
        fn inline_view_state(&self) -> Option<&InlineViewState> {
            None
        }
        /// General inline UI state shown above input.
        fn inline_ui_state(&self) -> Option<InlineUiStateRef<'_>> {
            self.inline_interactive_state()
                .map(InlineUiStateRef::Interactive)
                .or_else(|| self.inline_view_state().map(InlineUiStateRef::View))
        }
        /// Changelog overlay scroll offset (None = not showing)
        // ---- Overlay ----
        fn changelog_scroll(&self) -> Option<usize>;
        /// Help overlay scroll offset (None = not showing)
        fn help_scroll(&self) -> Option<usize>;
        /// Model status overlay scroll offset and markdown content (None = not showing)
        fn model_status_overlay(&self) -> Option<(usize, &str)> {
            None
        }
        /// Project commit log overlay (None = not showing)
        fn commit_log_overlay(&self) -> Option<&app::CommitLogOverlay> {
            None
        }
        /// Session picker overlay for /resume command
        fn session_picker_overlay(
            &self,
        ) -> Option<&std::cell::RefCell<session_picker::SessionPicker>>;
        /// Login picker overlay for /login command
        fn login_picker_overlay(&self) -> Option<&std::cell::RefCell<login_picker::LoginPicker>>;
        /// Account picker overlay for /accounts command
        fn account_picker_overlay(
            &self,
        ) -> Option<&std::cell::RefCell<account_picker::AccountPicker>>;
        /// `/mcp` or `/skills` dialog
        fn dialog(&self) -> Option<&dialog::Dialog> {
            None
        }
        /// Usage overlay for /usage command
        fn usage_overlay(&self) -> Option<&std::cell::RefCell<usage_overlay::UsageOverlay>>;
        /// Working directory for this session
        // ---- Misc ----
        fn working_dir(&self) -> Option<String>;
        /// Current git branch of the working directory, if in a repo.
        fn git_branch(&self) -> Option<String> {
            None
        }
        /// Remote machine this session runs on (SSH host, cloud VM, or serverless
        /// runtime), shown on the status line. Embedded views override it with
        /// their own host.
        fn remote_machine(&self) -> Option<String> {
            ssh_remote_host().or_else(serverless_runtime_label)
        }
        /// Monotonic clock for viewport animations
        fn now_millis(&self) -> u64;
        /// UI state for live copy badge highlighting / feedback
        // ---- Copy selection ----
        fn copy_badge_ui(&self) -> crate::tui::CopyBadgeUiState;
        /// Whether modal in-app copy selection mode is active.
        fn copy_selection_mode(&self) -> bool;
        /// Current in-app copy selection range, if any.
        fn copy_selection_range(&self) -> Option<CopySelectionRange>;
        /// Persistent status for in-app copy selection mode.
        fn copy_selection_status(&self) -> Option<CopySelectionStatus>;
        /// Editable composer selection as an ordered byte range into `input()`.
        fn input_selection_range(&self) -> Option<(usize, usize)> {
            None
        }

        /// The composer follows the selection endpoint only during a mouse drag.
        fn input_drag_scroll_offset(&self) -> Option<usize> {
            None
        }
        /// Whether the first-run onboarding empty state is being previewed in this session.
        // ---- Onboarding ----
        fn onboarding_preview_mode(&self) -> bool {
            false
        }
        /// Whether to render the dedicated first-run onboarding welcome screen
        /// (gray telemetry header, prominent donut, welcome text, and the login
        /// prompt). True for brand-new installs / unauthenticated users, or when
        /// previewing onboarding.
        fn onboarding_welcome_active(&self) -> bool {
            self.onboarding_preview_mode()
        }
        /// What the onboarding welcome screen should render in its body. Returns
        /// `Suggestions` by default (the starter cards); the guided flow overrides
        /// this to drive the model-select and continue-prompt phases.
        fn onboarding_welcome_kind(&self) -> OnboardingWelcomeKind {
            OnboardingWelcomeKind::Suggestions
        }
        /// Suggestion prompts for new users (shown in initial empty state).
        /// Returns (label, prompt_text) pairs. Empty if user is experienced or not authenticated.
        fn suggestion_prompts(&self) -> Vec<(String, String)>;
        /// Cache TTL status - shows whether the prompt cache is warm/cold based on idle time
        fn cache_ttl_status(&self) -> Option<CacheTtlInfo>;
        /// Keep a reset offer visible briefly without rearming on usage refresh.
        fn reset_hint_visible(&self, _key: &str) -> bool {
            true
        }
        /// Read-only reset guidance for the active OpenAI OAuth account.
        fn openai_reset_hint(&self) -> Option<String> {
            // SSH sessions may use a different login on the remote host. Local
            // cached credits cannot establish reset availability for that account.
            if self.is_processing() || is_ssh_remote() {
                return None;
            }
            let data = self.info_widget_data();
            let auth_method = data.auth_method;
            if auth_method != info_widget::AuthMethod::OpenAIOAuth {
                return None;
            }
            let usage = crate::usage::get_openai_usage_sync();
            // This window's account (its pin), else the default account.
            let account_label = data
                .window_account
                .map(|account| account.label)
                .or_else(crate::auth::codex::active_account_label);
            let hint = crate::tui::ui::input_ui::openai_reset_status_hint(
                auth_method,
                &usage,
                account_label.as_deref(),
            )?;
            let credits = usage.openai_reset_credits.as_ref()?;
            // Stable across polling and countdown changes. A different account or
            // number of credits is a new offer worth showing again.
            let key = format!("{:?}:{}", account_label, credits.available_count);
            self.reset_hint_visible(&key).then_some(hint)
        }
        /// Whether the notification line has content to show
        fn has_notification(&self) -> bool {
            if self.voice_input_status().is_some() {
                return true;
            }
            if self.openai_reset_hint().is_some() {
                return true;
            }
            if self.copy_selection_status().is_some() {
                return true;
            }
            if crate::tui::ui::recent_flicker_ui_notice().is_some() {
                return true;
            }
            if self.status_notice().is_some() {
                return true;
            }
            if self.learn_hint().is_some() {
                return true;
            }
            if self.hotkey_feedback().is_some() {
                return true;
            }
            if self.has_stashed_input() {
                return true;
            }
            if !self.is_processing() {
                let info = self.info_widget_data();
                if scheduled_notification_text(info.ambient_info.as_ref()).is_some() {
                    return true;
                }
                if let Some(cache_info) = self.cache_ttl_status()
                    && cache_info.expiry_notification_active()
                {
                    return true;
                }
            }
            false
        }
    };
}
pub(super) use panel_methods;
