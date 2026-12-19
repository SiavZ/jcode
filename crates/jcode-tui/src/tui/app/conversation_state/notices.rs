// Purpose: Manage status expiration, clearing startup progress, history waits and quit confirmation.
// Invariants: Quitting needs a second press within two seconds, and the session is closed and saved before the app quits.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// └── crates/jcode-tui/src/tui/app.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── ./crates/jcode-tui/src/tui/app/agent_profiles/{sources.rs} ./crates/jcode-tui/src/tui/app/auth/{activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_copilot.rs, auth_muse.rs, azure.rs, claude_oauth.rs, compatible_activation.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{completion.rs, external_import.rs, google_oauth.rs, grok_build.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{jcode_account.rs, key_detection.rs, key_prompts.rs, login_input.rs, logout.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{muse_stale_tests.rs, muse_tests.rs, openai_oauth.rs, providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_add_replace.rs, auth_account_commands.rs, auth_account_picker.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_picker_input.rs, auth_antigravity_cli.rs, auth_claude_cli.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_claude_cli_control.rs, auth_provider_settings.rs, conversation_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/{copy_selection.rs, inline_interactive_model_picker.rs, input_images.rs}
// ├── ./crates/jcode-tui/src/tui/app/{input_selection.rs, local.rs, model_context_commands.rs, model_context_countdown.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_fallback_recovery.rs, model_context_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_offers.rs, model_context_switching.rs, model_context_turn_error.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_usage_cards.rs, navigation_repository_links.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_flow_control.rs, onboarding_serverless_part_01.rs, onboarding_sim.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_peer.rs, prompt_history_switch.rs, remote_followups.rs, rewind.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_info.rs, state_ui_info_helpers.rs, state_ui_maintenance.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_maintenance_merge.rs, state_ui_messages_clear.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_compacted_history.rs, state_ui_messages_paging.rs, state_ui_panels.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_panels_apply.rs, state_ui_runtime.rs, state_ui_storage_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/{subscribe_nudge.rs, swarm_navigation.rs, tasks_dialog.rs, tasks_dialog_stop.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle.rs, tui_lifecycle_keybindings.rs, tui_lifecycle_reload_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_remote_startup.rs, tui_lifecycle_runtime_dev.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime_session.rs, tui_state_panel.rs, turn.rs, turn_memory.rs}
// ├── ./crates/jcode-tui/src/tui/app/{usage_limit_notice.rs, usage_remote_recovery.rs, window_account.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{account_center.rs, actions.rs, credentials.rs, cycle.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{login_keys.rs, onboarding.rs, picker.rs, poll.rs, private_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{start.rs} ./crates/jcode-tui/src/tui/app/commands/{agents.rs, display.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{goals.rs, help.rs, metadata.rs, navigation.rs, poke.rs, session.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{settings.rs, ssh.rs} ./crates/jcode-tui/src/tui/app/commands_cloud/{failure.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{handoff.rs} ./crates/jcode-tui/src/tui/app/commands_review/{controls.rs}
// ├── ./crates/jcode-tui/src/tui/app/conversation_state/{recovery.rs} ./crates/jcode-tui/src/tui/app/debug/{presentation.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_fixtures.rs, migration.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{accounts.rs, confirm.rs, effort_step.rs, favorites.rs, keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{model_choice.rs, picker_cache.rs, resume.rs, route_load.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{session_actions.rs, session_load.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{basic_keys.rs, clipboard.rs, control_keys.rs, drops.rs, editing.rs, followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{modal.rs, newline.rs, paste_completion.rs, paste_dispatch.rs, queue.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{session_routing.rs, shortcuts.rs, submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/input_images/{attachment.rs, draft.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/{poll.rs} ./crates/jcode-tui/src/tui/app/local/{background.rs, events.rs}
// ├── ./crates/jcode-tui/src/tui/app/misc_ui/{overlays.rs, throughput.rs}
// ├── ./crates/jcode-tui/src/tui/app/navigation/{diagram.rs, mouse.rs, panels.rs, targets.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{imports.rs, navigation.rs, projects.rs, readiness.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{startup.rs, validation.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{disconnected.rs, dispatch.rs, effort.rs, input_dispatch.rs, login_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{queue_recovery.rs, queued.rs, retry.rs, server_event_handlers.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_events.rs, server_events_event_dispatch.rs, ssh_sessions.rs, terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{tick.rs, watchdog.rs, workspace.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{split.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{client_commands.rs, enter.rs, key_events.rs, model_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{planning_commands.rs, review_commands.rs, rewind.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{session_commands.rs, tiers.rs, update.rs, workflow_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/key_events/{shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs, recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{actions.rs, catalog.rs, collaboration.rs, errors.rs, history.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{injections.rs, model_changed.rs, notifications.rs, progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{session.rs, stream.rs, terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/rewind/{local.rs} ./crates/jcode-tui/src/tui/app/swarm_navigation/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs}
// └── ./crates/jcode-tui/src/tui/app/todos_view/{panel.rs} ./crates/jcode-tui/src/tui/app/window_account/{local.rs, remote.rs}
use super::*;

impl App {
    pub fn set_status_notice(&mut self, text: impl Into<String>) {
        self.status_notice = Some((text.into(), Instant::now()));
    }

    /// Drop a status notice whose display window has passed and report whether
    /// that changed the screen.
    ///
    /// The renderer already hides expired notices, but nothing else asks for a
    /// frame at that moment. A freshly reloaded client counts as deep idle (no
    /// stream activity, no keypress yet), so periodic redraws are skipped and
    /// the last painted notice, e.g. "Waiting for reload handoff...", stayed on
    /// screen until the user pressed a key.
    pub(in crate::tui::app) fn retire_expired_status_notice(&mut self) -> bool {
        let expired = self
            .status_notice
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > STATUS_NOTICE_TTL);
        if expired {
            self.status_notice = None;
        }
        expired
    }

    pub(crate) fn clear_remote_startup_phase(&mut self) {
        self.remote_startup_phase = None;
        self.remote_startup_phase_started = None;
    }

    /// Begin (or restart) the per-connection history-recovery budget.
    ///
    /// Called when a remote connection starts waiting for the bootstrap
    /// `History` payload. Each fresh connection gets a clean budget so a stall on
    /// one connection does not exhaust the retries available to the next.
    pub(crate) fn begin_remote_history_wait(&mut self) {
        self.remote_history_wait_started = Some(Instant::now());
        self.remote_history_recovery_attempts = 0;
        self.remote_history_recovery_last_attempt = None;
    }

    /// Clear the history-recovery watchdog once history has loaded (or the
    /// connection is no longer waiting on it).
    pub(crate) fn clear_remote_history_wait(&mut self) {
        self.remote_history_wait_started = None;
        self.remote_history_recovery_attempts = 0;
        self.remote_history_recovery_last_attempt = None;
    }

    pub(in crate::tui::app) fn extract_thought_line(text: &str) -> Option<String> {
        let trimmed = text.trim();
        if trimmed.starts_with("Thought for ") && trimmed.ends_with('s') {
            Some(trimmed.to_string())
        } else {
            None
        }
    }

    /// Handle quit request (Ctrl+C/Ctrl+D). Returns true if should actually quit.
    pub(in crate::tui::app) fn handle_quit_request(&mut self) -> bool {
        const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

        if let Some(pending_time) = self.quit_pending
            && pending_time.elapsed() < QUIT_TIMEOUT
        {
            self.session.provider_session_id = self.provider_session_id.clone();
            crate::telemetry::end_session_with_reason(
                self.provider.name(),
                &self.provider.model(),
                crate::telemetry::SessionEndReason::NormalExit,
            );
            self.session.mark_closed();
            let _ = self.session.save();
            self.should_quit = true;
            return true;
        }

        // First press or timeout expired - show warning
        self.quit_pending = Some(Instant::now());
        self.set_status_notice("Press Ctrl+C again to quit");
        false
    }
}
