// Purpose: Handle session overlay keys, deferred search submission and batch recovery.
// Invariants: Apply the selected resume mode and block local recovery in remote SSH sessions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/queued_picker_submission_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// └── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn handle_batch_crash_restore(&mut self, session_ids: &[String]) {
        if super::super::commands_dispatch::ssh_local_action_blocked(self, "Local session recovery")
        {
            return;
        }
        let recovered = match crate::session::recover_crashed_sessions_by_ids(session_ids) {
            Ok(ids) => ids,
            Err(e) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to recover crashed sessions: {}",
                    e
                )));
                return;
            }
        };

        if recovered.is_empty() {
            self.push_display_message(DisplayMessage::system(
                "No crashed sessions found in the selected restore group.".to_string(),
            ));
            return;
        }

        let exe = launch_client_executable();
        let cwd = std::env::current_dir().unwrap_or_default();
        let socket = jcode_env::var("JCODE_SOCKET").ok();
        let mut spawned = 0usize;
        let mut failed = Vec::new();

        for session_id in &recovered {
            let mut session_cwd = cwd.clone();
            if let Ok(session) = crate::session::Session::load_startup_stub(session_id)
                && let Some(dir) = session.working_dir.as_deref()
                && std::path::Path::new(dir).is_dir()
            {
                session_cwd = std::path::PathBuf::from(dir);
            }

            match spawn_in_new_terminal(&exe, session_id, &session_cwd, socket.as_deref()) {
                Ok(true) => spawned += 1,
                Ok(false) => failed.push(session_id.clone()),
                Err(e) => {
                    crate::logging::error(&format!(
                        "Failed to spawn session {}: {}",
                        session_id, e
                    ));
                    failed.push(session_id.clone());
                }
            }
        }

        // Single recovered session that could not get a new terminal: resume it
        // in the current terminal instead of forcing a manual command (#203).
        if spawned == 0 && recovered.len() == 1 && failed.len() == 1 {
            self.handle_session_picker_current_terminal_selection(&[ResumeTarget::JcodeSession {
                session_id: recovered[0].clone(),
            }]);
            return;
        }
        if spawned > 0 && failed.is_empty() {
            self.push_display_message(DisplayMessage::system(format!(
                "Restored {} crashed session(s) in new windows.",
                spawned
            )));
            self.set_status_notice(format!("Restored {} session(s)", spawned));
        } else if spawned > 0 {
            let manual: Vec<String> = failed
                .iter()
                .map(|id| format!("  jcode --resume {}", id))
                .collect();
            self.push_display_message(DisplayMessage::system(format!(
                "Restored {} session(s) in new windows. {} failed:\n{}",
                spawned,
                failed.len(),
                manual.join("\n")
            )));
        } else {
            let manual: Vec<String> = recovered
                .iter()
                .map(|id| format!("  jcode --resume {}", id))
                .collect();
            self.push_display_message(DisplayMessage::system(format!(
                "No terminal found. Resume manually:\n{}",
                manual.join("\n")
            )));
        }
    }

    pub(in crate::tui::app) fn handle_session_picker_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<()> {
        if super::super::commands_dispatch::ssh_local_action_blocked(self, "Local session picker") {
            self.session_picker_overlay = None;
            return Ok(());
        }
        let action = {
            let Some(picker_cell) = self.session_picker_overlay.as_ref() else {
                return Ok(());
            };
            let mut picker = picker_cell.borrow_mut();
            picker.handle_overlay_key(code, modifiers)?
        };
        self.handle_session_picker_action(action);
        Ok(())
    }

    pub(in crate::tui::app) fn poll_session_picker_search_submission(&mut self) -> bool {
        let Some(picker_cell) = self.session_picker_overlay.as_ref() else {
            return false;
        };
        let (pending, action) = {
            let mut picker = picker_cell.borrow_mut();
            (
                picker.search_submission_pending(),
                picker.poll_search_submission(),
            )
        };
        let Some(action) = action else {
            return pending;
        };
        self.handle_session_picker_action(action);
        true
    }

    fn handle_session_picker_action(&mut self, action: OverlayAction) {
        match action {
            OverlayAction::Continue => {}
            OverlayAction::Close => {
                self.session_picker_overlay = None;
                if self.session_picker_mode == SessionPickerMode::Onboarding {
                    // Escaping the onboarding choice starts a clean new session.
                    self.session_picker_mode = SessionPickerMode::Resume;
                    self.onboarding_show_suggestions();
                } else {
                    self.session_picker_mode = SessionPickerMode::Resume;
                }
            }
            OverlayAction::Selected(result)
                if matches!(self.session_picker_mode, SessionPickerMode::Onboarding) =>
            {
                use crate::serverless::gateway::client_view::Choice;
                let ids = match result {
                    PickerResult::Selected(ids)
                    | PickerResult::SelectedInNewTerminal(ids)
                    | PickerResult::SelectedInCurrentTerminal(ids) => ids,
                    PickerResult::TakeOverClaude(target) => {
                        if self.handle_live_claude_takeover(&target) {
                            self.onboarding_finish();
                        }
                        return;
                    }
                    PickerResult::RestoreCrashedGroup(_) => Vec::new(),
                    PickerResult::StartNewSession => {
                        // User explicitly chose to start fresh; close the picker
                        // and show the onboarding suggestion cards.
                        self.note_setup_choice(Choice::StartNewSession);
                        self.session_picker_overlay = None;
                        self.session_picker_mode = SessionPickerMode::Resume;
                        self.onboarding_show_suggestions();
                        return;
                    }
                    PickerResult::ReviewRecentProject => {
                        self.note_setup_choice(Choice::ReviewRecentProject);
                        self.session_picker_overlay = None;
                        self.session_picker_mode = SessionPickerMode::Resume;
                        self.onboarding_start_recent_project_review();
                        return;
                    }
                };
                self.session_picker_overlay = None;
                self.session_picker_mode = SessionPickerMode::Resume;
                if ids.is_empty() {
                    self.onboarding_show_suggestions();
                } else {
                    // Single-select: resume only the first chosen transcript.
                    self.handle_session_picker_current_terminal_selection(&ids[..1]);
                    self.onboarding_finish();
                }
            }
            OverlayAction::Selected(PickerResult::Selected(ids))
            | OverlayAction::Selected(PickerResult::SelectedInNewTerminal(ids)) => {
                self.handle_session_picker_selection(&ids);
                if let Some(picker_cell) = self.session_picker_overlay.as_ref() {
                    picker_cell.borrow_mut().clear_selected_sessions();
                }
            }
            OverlayAction::Selected(PickerResult::SelectedInCurrentTerminal(ids)) => {
                if self.session_picker_mode == SessionPickerMode::CatchUp {
                    self.handle_session_picker_selection(&ids);
                    if let Some(picker_cell) = self.session_picker_overlay.as_ref() {
                        picker_cell.borrow_mut().clear_selected_sessions();
                    }
                } else {
                    self.handle_session_picker_current_terminal_selection(&ids);
                }
            }
            OverlayAction::Selected(PickerResult::TakeOverClaude(target)) => {
                let _ = self.handle_live_claude_takeover(&target);
            }
            OverlayAction::Selected(PickerResult::RestoreCrashedGroup(session_ids)) => {
                self.handle_batch_crash_restore(&session_ids);
            }
            OverlayAction::Selected(PickerResult::StartNewSession) => {
                // Only the onboarding picker emits this, and that case is
                // handled by the onboarding arm above. Outside onboarding,
                // treat it as a no-op close.
                self.session_picker_overlay = None;
                self.session_picker_mode = SessionPickerMode::Resume;
            }
            OverlayAction::Selected(PickerResult::ReviewRecentProject) => {
                // Only the onboarding picker emits this. Outside onboarding,
                // close defensively without launching a proactive turn.
                self.session_picker_overlay = None;
                self.session_picker_mode = SessionPickerMode::Resume;
            }
        }
    }
}
