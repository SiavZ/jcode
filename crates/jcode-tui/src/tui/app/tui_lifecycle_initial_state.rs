// Purpose: Construct the initial App state for local sessions, remote clients and replays.
// Invariants: Bootstrap prompts and prefetch models only for local startup and drain provider notices after construction.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/power_inhibit.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/prompt/guidance.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/runtime_memory_log/journal.rs
// ├── crates/jcode-base/src/runtime_memory_log/sampling.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions/state.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/ui_prefs.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/backend/startup_accounts.rs
// ├── crates/jcode-tui/src/tui/focus_carryover.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/workspace_client.rs
// └── external: tokio [runtime]
use super::*;

impl App {
    pub(super) fn from_session(
        provider: Arc<dyn Provider>,
        registry: Registry,
        session: Session,
        skills: Arc<SkillRegistry>,
        mcp_manager: Arc<RwLock<McpManager>>,
        local_timing: Option<(Instant, Duration)>,
    ) -> Self {
        let display = config().display.clone();
        let features = config().features.clone();
        let autoreview_enabled = session
            .autoreview_enabled
            .unwrap_or(config().autoreview.enabled);
        let autojudge_enabled = session
            .autojudge_enabled
            .unwrap_or(config().autojudge.enabled);
        let context_limit = provider.context_window() as u64;
        let mut runtime_memory_log = if crate::runtime_memory_log::client_logging_enabled() {
            Some(crate::runtime_memory_log::RuntimeMemoryLogController::new(
                crate::runtime_memory_log::client_logging_config(),
            ))
        } else {
            None
        };
        if let Some(controller) = runtime_memory_log.as_mut() {
            controller.defer_event(
                crate::runtime_memory_log::RuntimeMemoryLogEvent::new("startup", "client_started")
                    .with_session_id(session.id.clone())
                    .force_attribution(),
            );
        }
        let improve_mode = session.improve_mode.map(|mode| match mode {
            crate::session::SessionImproveMode::ImproveRun => ImproveMode::ImproveRun,
            crate::session::SessionImproveMode::ImprovePlan => ImproveMode::ImprovePlan,
            crate::session::SessionImproveMode::RefactorRun => ImproveMode::RefactorRun,
            crate::session::SessionImproveMode::RefactorPlan => ImproveMode::RefactorPlan,
        });
        let context_info = if let Some((t0, t_skills)) = local_timing {
            let t_session = t0.elapsed();

            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let provider_clone = Arc::clone(&provider);
                handle.spawn(async move {
                    let _ = provider_clone.prefetch_models().await;
                });
            }

            // Pre-compute context info so it shows on startup
            let available_skills = crate::skill_overrides::model_skill_infos(&skills);
            let (_, context_info) = crate::prompt::build_system_prompt_with_context(
                None,
                &available_skills,
                session.is_canary,
            );
            let t_prompt = t0.elapsed();
            crate::logging::info(&format!(
                "App::new timings: skills={:.1}ms session={:.1}ms prompt={:.1}ms total={:.1}ms",
                t_skills.as_secs_f64() * 1000.0,
                (t_session - t_skills).as_secs_f64() * 1000.0,
                (t_prompt - t_session).as_secs_f64() * 1000.0,
                t_prompt.as_secs_f64() * 1000.0,
            ));
            context_info
        } else {
            crate::logging::info("App::new_minimal_with_session: skipping skill/prompt bootstrap");
            crate::prompt::ContextInfo::default()
        };
        crate::telemetry::begin_session_with_parent(
            provider.name(),
            &provider.model(),
            session.parent_id.clone(),
            false,
        );

        let initial_last_response_at = session
            .messages
            .iter()
            .any(|m| m.role == crate::message::Role::Assistant)
            .then(|| std::time::SystemTime::from(session.updated_at));
        // Keep the empty slots explicit so a new App field still requires a startup decision.
        macro_rules! with_empty_slots {
            ([$($slot:ident),* $(,)?] $($fields:tt)*) => {
                Self { $($slot: None,)* $($fields)* }
            };
        }
        let mut app = with_empty_slots! {
            [
                pending_agent_model_request_id, pending_history_anchor, pending_resize_anchor,
                active_skill, upstream_provider, connection_type, status_detail,
                serving_route, peer_poke_fingerprint, hosted_failover_source, local_resume,
                restart_local_requested, pending_improve_mode_session, live_todo_worker_session,
                last_stream_activity, last_user_interaction, deferred_stream_done_id,
                deferred_stream_done_identity, remote_queue_retry_not_before,
                remote_resume_activity, queued_followup_starved_since,
                remote_interrupt_ack_deadline, pending_reload_reconnect_status, subagent_status,
                batch_progress, processing_started, visible_turn_started, last_api_completed,
                last_api_completed_provider, last_api_completed_model, last_turn_input_tokens,
                last_todo_ownership_fingerprint, final_response_todo_fingerprint,
                last_auto_poke_fingerprint, timed_loop, overnight_auto_poke,
                pending_provider_failover, pending_fallback_offer, pending_fallback_resend,
                pending_merge_offer, provider_session_id, rewind_undo_snapshot, quit_pending,
                last_resize_redraw, connection_phase_started, thinking_start,
                reasoning_block_start, reload_requested, rebuild_requested, update_requested,
                background_client_action, pending_background_client_reload, restart_requested,
                hibernate_exit_requested, cloud_handoff_requested, cloud_job,
                pending_cloud_handoff, cloud_interrupt_sent_for, cloud_recovery_context,
                startup_submit_deferred_reason, update_sim, onboarding_flow,
                onboarding_import_in_progress, onboarding_import_error,
                onboarding_import_failed_provider, onboarding_pending_model_validation,
                onboarding_recent_project_prefetch, copy_selection_anchor, copy_selection_cursor,
                copy_selection_pending_anchor, copy_selection_goal_column,
                copy_selection_edge_autoscroll, input_selection_scroll, debug_tx,
                remote_provider_name, remote_provider_model, remote_model_route, replay_facts,
                remote_resolved_credential, remote_provider_oauth_email,
                remote_provider_oauth_account_label, oauth_notice_displayed_at,
                remote_startup_phase, remote_startup_phase_started, pending_startup_transcript,
                pending_history_base, startup_display_snapshot, advertised_history_base,
                pending_initial_model_spec, remote_reasoning_effort, remote_service_tier,
                remote_available_service_tiers, remote_reported_service_tier, remote_transport,
                remote_compaction_mode, pending_remote_model_refresh_snapshot,
                remote_total_tokens, remote_token_usage_totals, remote_is_canary,
                remote_server_version, remote_server_has_update, pending_reload_session_id,
                remote_server_short_name, remote_server_icon, current_message_id,
                pending_remote_rewind_notice, remote_history_wait_started,
                remote_history_recovery_last_attempt, replay_elapsed_override,
                replay_processing_started_ms, remote_session_id, jarvis_speech,
                remote_swarm_members_received_at, file_activity_stack, swarm_plan_version,
                swarm_plan_swarm_id, pending_migration, remote_client_count, resume_session_id,
                requested_exit_code, last_injected_memory_signature, diagram_pane_anim_start,
                last_visible_diagram_hash, panel_image_preview, remote_todos_payload,
                remote_todos_requested_at, pinned_todos_payload, pinned_plan_balance_row,
                pinned_todos_checked_at, last_side_panel_refresh, last_client_focus_recorded_at,
                last_client_focus_session_id, last_side_panel_focus_id,
                pinned_images_auto_hide_deadline, inline_view_state, inline_interactive_state,
                model_picker_cache, recent_authenticated_provider, pending_model_picker_load,
                pending_model_switch, pending_route_selection, pending_automatic_failover_route,
                pending_automatic_failover_request_id, pending_automatic_failover_started,
                pending_reasoning_effort, pending_prompt_after_model_switch,
                pending_prompt_before_history, pending_startup_prompt_echo,
                pending_account_picker_action, window_account_failover,
                pending_account_switch_target, voice_input, voice_input_last_press,
                external_voice, dictation_session, dictation_request_id,
                dictation_target_session_id, scroll_bookmark, stashed_input,
                input_selection_anchor, input_typing_undo, history_draft, status_notice,
                learn_hint, hotkey_feedback, hotkey_usage, last_unknown_hotkey_notice,
                pending_startup_notice, active_experimental_feature_notice, interleave_message,
                soft_interrupt_recovery, pending_split_startup_message,
                pending_split_parent_session_id, pending_split_prompt,
                pending_split_model_override, pending_split_provider_key_override,
                pending_split_label, pending_split_started_at, pending_local_transfer,
                tab_completion_state, rate_limit_reset, credentials_changed_at,
                account_change_resend_at, rate_limit_pending_message, last_stream_error,
                last_submitted_input, last_submitted_draft, restored_failed_input,
                ambient_system_prompt, pending_login, remote_login, pending_account_input,
                pending_ssh_remote_name, last_mouse_scroll, mouse_scroll_target, changelog_scroll,
                help_scroll, model_status_scroll, commit_log_overlay, session_picker_overlay,
                pending_session_picker_load, pending_catchup_resume, in_flight_catchup_resume,
                login_picker_overlay, account_picker_overlay, dialog, mcp_request_id,
                agent_profile_picker_request_id, usage_overlay, usage_provider_filter,
                last_overnight_card_refresh, prompt_history_search, persisted_prompt_history,
            ]
            provider,
            registry,
            skills,
            mcp_manager,
            messages: Vec::new(),
            session,
            agent_models_global_scope: false,
            display_messages: Vec::new(),
            display_messages_version: 0,
            display_user_message_count: 0,
            display_edit_tool_message_count: 0,
            display_edit_line_counts: (0, 0),
            terminal_title: RefCell::new(terminal_title::TerminalTitleState::default()),
            compacted_history_lazy: CompactedHistoryLazyState::default(),
            recent_history_paging: Default::default(),
            input: String::new(),
            reset_hint_seen: RefCell::new(None),
            command_candidates_cache: RefCell::new(None),
            command_suggestions_cache: RefCell::new(None),
            command_suggestions_epoch: std::cell::Cell::new(0),
            cursor_pos: 0,
            scroll_offset: 0,
            auto_scroll_paused: false,
            is_processing: false,
            streaming: StreamingProgress::default(),
            power_inhibitor: crate::power_inhibit::PowerInhibitor::new(),
            should_quit: false,
            queued_messages: Vec::new(),
            typed_prompts: Vec::new(),
            queued_message_images: Vec::new(),
            queued_commands: Vec::new(),
            queued_command_attachments: Vec::new(),
            hidden_queued_system_messages: Vec::new(),
            poke_timing: Default::default(),
            remote_serverless_account_confirmed: false,
            experience: Default::default(),
            observation: Default::default(),
            accept_startup_pastes: true,
            token_accounting: TokenAccounting::default(),
            kv_cache: KvCacheState::default(),
            cost: CostState::default(),
            context_limit,
            context_warning_shown: false,
            context_info,
            context_revision: 0,
            last_response_at: initial_last_response_at,
            stream_message_ended: false,
            remote_turn_fence: Default::default(),
            scheduled_reload_recoveries: HashSet::new(),
            reload_recovery_dispatch_pending: false,
            status: ProcessingStatus::default(),
            pending_turn: false,
            auto_poke_incomplete_todos: features.auto_poke,
            auto_poke_default_on: features.auto_poke,
            todo_confidence_spike_challenged: false,
            todo_gate_digest_delivered: false,
            todo_completion_gate_attempts: 0,
            todo_final_response_requested: false,
            auto_poke_attempts: 0,
            turn_guardrail_stopped: false,
            consecutive_guardrail_stops: 0,
            automatic_failover_targets: Vec::new(),
            automatic_failover_stopped: false,
            session_save_pending: false,
            streaming_tool_calls: Vec::new(),
            attempt_committed_assistant_messages: 0,
            remote_turn_streamed_output: false,
            rewind_ui: Default::default(),
            cancel_requested: false,
            resize_redraw_pending: false,
            mcp_server_names: Vec::new(), // Vec<(name, tool_count)>
            stream_buffer: StreamBuffer::new(),
            thought_line_inserted: false,
            thinking_buffer: String::new(),
            thinking_prefix_emitted: false,
            reasoning_streaming: false,
            reasoning_pending_line: String::new(),
            reasoning_partial_len: 0,
            turn_reasoning_traces: Vec::new(),
            cloud_remote_interrupt_pending: false,
            cloud_recovery_auto_pending: false,
            cloud_recovery_auto_attempted: Default::default(),
            pasted_contents: Vec::new(),
            pending_images: Vec::new(),
            input_image_markers: Default::default(),
            prompt_history_backfill: (None, 0),
            route_next_prompt_to_new_session: false,
            submit_input_on_startup: false,
            onboarding_preview_mode: false,
            onboarding_sim: false,
            onboarding_auto_model_selection_active: Arc::new(AtomicBool::new(false)),
            onboarding_auto_model_selection_baseline: Arc::new(std::sync::Mutex::new(None)),
            onboarding_startup_checked: false,
            copy_badge_ui: CopyBadgeUiState::default(),
            copy_selection_mode: false,
            copy_selection_dragging: false,
            remote_client_instance_id: crate::id::new_id("client"),
            claude_cli_controls: Default::default(),
            pending_startup_accounts: backend::take_startup_accounts(),
            remote_model_catalog_generation: 0,
            remote_session_facts_provisional: false,
            model_catalog_after_history: false,
            remote_effort_state: Default::default(),
            remote_service_tier_confirmation_pending: false,
            remote_available_entries: Vec::new(),
            remote_model_options: Vec::new(),
            remote_model_routes_stale: false,
            remote_mcp_servers: Vec::new(),
            remote_skills: Vec::new(),
            pending_server_reload: false,
            server_auto_reload_attempts: 0,
            is_remote: false,
            runtime_mode: AppRuntimeMode::TestHarness,
            ssh_sessions: remote::ssh_sessions::State::default(),
            remote_history_recovery_attempts: 0,
            server_spawning: false,
            is_replay: false,
            suppress_terminal_title_updates: false,
            tool_call_ids: HashSet::new(),
            tool_result_ids: HashSet::new(),
            tool_output_scan_index: 0,
            cloud_environment: Default::default(),
            jarvis_listener: Default::default(),
            remote_sessions: Vec::new(),
            remote_side_pane_images: Vec::new(),
            side_pane_images_signature_cache: std::cell::Cell::new(None),
            remote_swarm_members: Vec::new(),
            swarm_last_message_at: std::collections::HashMap::new(),
            swarm_plan_items: Vec::new(),
            known_stable_version: crate::build::read_stable_version().ok().flatten(),
            last_version_check: Some(Instant::now()),
            memory_enabled: features.memory,
            autoreview_enabled,
            autojudge_enabled,
            improve_mode,
            swarm_enabled: features.swarm,
            debug_force_inline_gallery: false,
            swarm_panel_selected: 0,
            swarm_panel_focused: false,
            task_pill_selected: false,
            task_stop: Default::default(),
            swarm_panel_full_page: false,
            swarm_navigation: Default::default(),
            diff_mode: display.diff_mode,
            centered: display.centered,
            diagram_mode: display.diagram_mode,
            diagram_focus: false,
            diagram_index: 0,
            diagram_scroll_x: 0,
            diagram_scroll_y: 0,
            diagram_pane_ratio: 40,
            diagram_pane_ratio_from: 40,
            diagram_pane_ratio_target: 40,
            diagram_pane_ratio_user_adjusted: false,
            diagram_pane_enabled: true,
            diagram_pane_position: crate::config::DiagramPanePosition::default(),
            diagram_zoom: 100,
            diagram_pane_dragging: false,
            diff_pane_scroll: 0,
            diff_pane_scroll_x: 0,
            side_panel_image_zoom_percent: 100,
            diff_pane_focus: false,
            diff_pane_auto_scroll: true,
            side_panel: crate::side_panel::SidePanelSnapshot::default(),
            observe_mode_enabled: false,
            observe_page_markdown: String::new(),
            observe_page_updated_at_ms: 0,
            split_view_enabled: false,
            split_view_markdown: String::new(),
            split_view_updated_at_ms: 0,
            split_view_rendered_display_version: 0,
            split_view_rendered_streaming_hash: 0,
            todos_view_enabled: false,
            todos_view_markdown: String::new(),
            todos_view_updated_at_ms: 0,
            todos_view_rendered_hash: 0,
            remote_todos_cache: Default::default(),
            remote_todos_pushed: false,
            todo_card_rendered_hash: 0,
            todo_completion_report: Default::default(),
            justrust_status: Default::default(),
            sync_wait_ratio: Default::default(),
            pinned_todos_rendered_hash: 0,
            pinned_todos_expanded: false,
            background_task_rows: Vec::new(),
            side_panel_user_hidden: false,
            side_panel_fullscreen: false,
            side_panel_explicit_hidden: false,
            pin_images: display.pin_images,
            inline_images_visible: super::super::ui_prefs::inline_images_visible(),
            expanded_images: std::collections::HashMap::new(),
            expanded_images_version: 0,
            pinned_images_seen_count: 0,
            chat_native_scrollbar: display.native_scrollbars.chat,
            side_panel_native_scrollbar: display.native_scrollbars.side_panel,
            model_picker_catalog_revision: 0,
            auth_catalog_refresh_pending: false,
            model_picker_load_request_id: 0,
            suppress_next_reasoning_effort_message: false,
            remote_model_switch_in_flight: false,
            window_accounts: Vec::new(),
            pending_account_requests: Default::default(),
            model_switch_keys: keybind::load_model_switch_keys(),
            effort_switch_keys: keybind::load_effort_switch_keys(),
            speed_switch_keys: keybind::load_speed_switch_keys(),
            centered_toggle_keys: keybind::load_centered_toggle_key(),
            toggle_keys: keybind::load_toggle_keys(),
            workspace_navigation_keys: keybind::load_workspace_navigation_keys(),
            dictation_key: keybind::load_dictation_key(),
            new_terminal_key: keybind::load_new_terminal_key(),
            open_resume_key: keybind::load_open_resume_key(),
            voice_input_key: keybind::load_voice_input_key(),
            fallback_switch_key: keybind::load_fallback_switch_key(),
            scroll_keys: keybind::load_scroll_keys(),
            keybindings_config_generation: crate::config::config_reload_generation(),
            dictation_in_flight: false,
            typing_scroll_lock: false,
            input_undo_stack: Vec::new(),
            input_undo_image_counts: Vec::new(),
            cleared_draft_images: Vec::new(),
            input_selection_clicks: Default::default(),
            terminal_reply_filter: Default::default(),
            learn_hint_shown_this_session: false,
            terminal_setup_hint_shown_this_session: false,
            swarm_hint_shown_this_session: false,
            subscribe_nudge: Default::default(),
            unknown_hotkey_seen: std::collections::HashMap::new(),
            experimental_feature_warnings_seen: HashSet::new(),
            interleave_images: Vec::new(),
            pending_soft_interrupts: Vec::new(),
            pending_soft_interrupt_images: Vec::new(),
            pending_soft_interrupt_requests: Vec::new(),
            sent_soft_interrupts: Vec::new(),
            autoreview_after_current_turn: false,
            autojudge_after_current_turn: false,
            pending_split_request: false,
            pending_transfer_request: false,
            queue_mode: display.queue_mode,
            auto_server_reload: display.auto_server_reload,
            pending_queued_dispatch: false,
            command_suggestion_selected: 0,
            app_started: Instant::now(),
            client_focused: crate::tui::focus_carryover::initial_focus(),
            client_focus_confirmed: crate::tui::focus_carryover::initial_confirmed(),
            runtime_memory_log,
            idle_heap_release: Default::default(),
            idle_hibernation: Default::default(),
            client_binary_mtime: std::env::current_exe()
                .ok()
                .filter(|p| !crate::build::is_dynamic_loader_path(p))
                .and_then(|p| std::fs::metadata(&p).ok())
                .and_then(|m| m.modified().ok()),
            local_usage_limit_resume_attempts: 0,
            consecutive_credential_failures: 0,
            reload_info: Vec::new(),
            debug_trace: DebugTrace::new(),
            streaming_md_renderer: RefCell::new(IncrementalMarkdownRenderer::new(None)),
            remote_login_onboarding: Default::default(),
            force_full_redraw: false,
            force_full_repaint: false,
            mouse_scroll_queue: 0,
            jump_to_bottom_mouse_down: false,
            agent_edited_cache: std::cell::RefCell::new(None),
            model_status_content: String::new(),
            session_picker_mode: SessionPickerMode::Resume,
            catchup_return_stack: Vec::new(),
            agent_profile_request_ids: Default::default(),
            agent_profile_ui: Default::default(),
            mcp_approval_checked: false,
            usage_report_refreshing: false,
            usage_reset: Default::default(),
            productivity_refreshing: false,
            workspace_client: crate::tui::workspace_client::WorkspaceClientState::default(),
            prompt_history_scope: Default::default(),
        };

        for notice in app.provider.drain_startup_notices() {
            app.status_notice = Some((notice, Instant::now()));
        }

        app
    }
}
