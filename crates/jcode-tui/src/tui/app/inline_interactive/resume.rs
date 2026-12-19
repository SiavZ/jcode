// Purpose: Resume chosen sessions in place or in new terminals and handle live takeover.
// Invariants: Respect cloud ownership and current-session checks before changing history or launching a terminal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-app-core/src/session_window.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/catchup.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/session_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cloud_resume_tests.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn handle_session_picker_selection(
        &mut self,
        targets: &[ResumeTarget],
    ) {
        if super::super::commands_dispatch::ssh_local_action_blocked(
            self,
            "Opening local session terminals",
        ) {
            return;
        }
        if targets.is_empty() {
            return;
        }

        if self.session_picker_mode == SessionPickerMode::CatchUp {
            let current_session_id = super::super::commands::active_session_id(self);
            let mut names = Vec::with_capacity(targets.len());
            for target in targets {
                let ResumeTarget::JcodeSession { session_id } = target else {
                    continue;
                };
                let queue_position = catchup_queue_position(&current_session_id, session_id);
                self.queue_catchup_resume(
                    session_id.to_string(),
                    Some(current_session_id.clone()),
                    queue_position,
                    true,
                );
                names.push(
                    crate::id::extract_session_name(session_id)
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| session_id.to_string()),
                );
            }

            if names.len() == 1 {
                self.push_display_message(DisplayMessage::system(format!(
                    "Queued Catch Up for {}.",
                    names[0],
                )));
                self.set_status_notice(format!("Catch Up → {}", names[0]));
            } else {
                self.push_display_message(DisplayMessage::system(format!(
                    "Queued Catch Up for {} sessions: {}.",
                    names.len(),
                    names.join(", "),
                )));
                self.set_status_notice(format!("Catch Up → {} sessions", names.len()));
            }
            return;
        }

        let default_cwd = std::env::current_dir().unwrap_or_default();
        let socket = jcode_env::var("JCODE_SOCKET").ok();
        let mut spawned = 0usize;
        let mut failed = Vec::new();
        let mut names = Vec::with_capacity(targets.len());

        for target in targets {
            let mut cwd = default_cwd.clone();
            if let Some(picker_cell) = self.session_picker_overlay.as_ref() {
                let picker = picker_cell.borrow();
                if let Some(session) = picker.session_for_target(target)
                    && let Some(dir) = session.working_dir.as_deref()
                    && std::path::Path::new(dir).is_dir()
                {
                    cwd = std::path::PathBuf::from(dir);
                }
            }

            let name = match target {
                ResumeTarget::JcodeSession { session_id } => {
                    crate::id::extract_session_name(session_id)
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| session_id.to_string())
                }
                ResumeTarget::ClaudeCodeSession { session_id, .. } => {
                    format!(
                        "Claude Code {}",
                        jcode_core::util::truncate_str(session_id, 8)
                    )
                }
                ResumeTarget::CodexSession { session_id, .. } => {
                    format!("Codex {}", jcode_core::util::truncate_str(session_id, 8))
                }
                ResumeTarget::PiSession { session_path } => std::path::Path::new(session_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Pi session")
                    .to_string(),
                ResumeTarget::OpenCodeSession { session_id, .. } => {
                    format!("OpenCode {}", jcode_core::util::truncate_str(session_id, 8))
                }
                ResumeTarget::CursorSession { session_id, .. } => {
                    format!("Cursor {}", jcode_core::util::truncate_str(session_id, 8))
                }
            };
            let resolved_target = match crate::import::resolve_resume_target_to_jcode(target) {
                Ok(target) => target,
                Err(err) => {
                    failed.push(format!("failed to import {}: {}", name, err));
                    continue;
                }
            };

            if let ResumeTarget::JcodeSession { session_id } = &resolved_target
                && crate::session_window::apply_resume_open_elsewhere(session_id)
                    == crate::session_window::OpenElsewhereOutcome::Moved
            {
                spawned += 1;
                names.push(name);
                continue;
            }

            match spawn_resume_target_in_new_terminal(&resolved_target, &cwd, socket.as_deref()) {
                Ok(true) => {
                    spawned += 1;
                    names.push(name);
                }
                Ok(false) | Err(_) => {
                    // No terminal emulator could be spawned. For a single jcode
                    // session, fall back to resuming in the current terminal
                    // instead of dead-ending with a manual command (issue #203).
                    if targets.len() == 1
                        && spawned == 0
                        && matches!(resolved_target, ResumeTarget::JcodeSession { .. })
                    {
                        self.handle_session_picker_current_terminal_selection(
                            std::slice::from_ref(target),
                        );
                        return;
                    }
                    failed.push(resume_target_manual_command(
                        &resolved_target,
                        socket.as_deref(),
                    ));
                }
            }
        }

        if spawned > 0 && failed.is_empty() {
            if names.len() == 1 {
                self.push_display_message(DisplayMessage::system(format!(
                    "Resumed {} in new window.",
                    names[0],
                )));
                self.set_status_notice(format!("Resumed {}", names[0]));
            } else {
                self.push_display_message(DisplayMessage::system(format!(
                    "Resumed {} sessions in new windows: {}.",
                    names.len(),
                    names.join(", "),
                )));
                self.set_status_notice(format!("Resumed {} sessions", names.len()));
            }
            return;
        }

        let manual: Vec<String> = failed.iter().map(|cmd| format!("  {}", cmd)).collect();

        if spawned > 0 {
            self.push_display_message(DisplayMessage::system(format!(
                "Resumed {} session(s) in new windows. {} failed:\n{}",
                spawned,
                failed.len(),
                manual.join("\n")
            )));
            self.set_status_notice(format!("Resumed {} session(s)", spawned));
        } else {
            self.push_display_message(DisplayMessage::system(format!(
                "No terminal found. Resume manually:\n{}",
                manual.join("\n")
            )));
        }
    }

    pub(in crate::tui::app) fn handle_session_picker_current_terminal_selection(
        &mut self,
        targets: &[ResumeTarget],
    ) {
        if super::super::commands_dispatch::ssh_local_action_blocked(
            self,
            "Importing local sessions",
        ) {
            return;
        }
        let Some(target) = targets.first() else {
            return;
        };

        let name = match target {
            ResumeTarget::JcodeSession { session_id } => {
                crate::id::extract_session_name(session_id)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| session_id.to_string())
            }
            ResumeTarget::ClaudeCodeSession { session_id, .. } => {
                format!(
                    "Claude Code {}",
                    jcode_core::util::truncate_str(session_id, 8)
                )
            }
            ResumeTarget::CodexSession { session_id, .. } => {
                format!("Codex {}", jcode_core::util::truncate_str(session_id, 8))
            }
            ResumeTarget::PiSession { session_path } => std::path::Path::new(session_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Pi session")
                .to_string(),
            ResumeTarget::OpenCodeSession { session_id, .. } => {
                format!("OpenCode {}", jcode_core::util::truncate_str(session_id, 8))
            }
            ResumeTarget::CursorSession { session_id, .. } => {
                format!("Cursor {}", jcode_core::util::truncate_str(session_id, 8))
            }
        };

        let resolved_target = match crate::import::resolve_resume_target_to_jcode(target) {
            Ok(target) => target,
            Err(err) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to import {}: {}",
                    name, err
                )));
                return;
            }
        };

        let ResumeTarget::JcodeSession { session_id } = resolved_target else {
            self.push_display_message(DisplayMessage::error(format!(
                "Cannot resume {} in the current terminal.",
                name
            )));
            return;
        };

        // Ownership takes precedence even over the picker entry labelled current:
        // its local transcript may have moved while this client was open.
        if let Some(lease) = crate::storage::read_session_lease(&session_id)
            && let Some(host) = lease.away_host
        {
            if self.is_processing
                || self.pending_turn
                || self.cloud_job.is_some()
                || self.cloud_handoff_blocks_work()
                || self.should_quit
            {
                self.push_display_message(DisplayMessage::error(
                    "Wait for the current turn or cloud handoff to finish before attaching to a cloud session.".to_string(),
                ));
                return;
            }
            // A picker selection consumes no composer command. In particular,
            // a typed `/cloud` is still an unsent draft, not an accepted command.
            if !self.input.trim().is_empty() {
                self.push_display_message(DisplayMessage::error(
                    "Cloud attach blocked: send or save the composer draft first. Nothing was removed.".to_string(),
                ));
                return;
            }
            // Reuse the cloud handoff guard before quitting this client. This
            // covers attachments, queues and unacknowledged interrupts.
            if !super::super::commands_cloud::check_cloud_handoff_input(self, "/cloud") {
                return;
            }
            self.cloud_handoff_requested = Some(CloudHandoff::RemoteResume {
                session_id,
                host,
                working_dir: lease.repo_root,
            });
            self.session_picker_overlay = None;
            self.session_picker_mode = SessionPickerMode::Resume;
            self.should_quit = true;
            return;
        }

        // Selecting the session we are already in (visible in the Active view,
        // labeled "current") should simply close the picker, not re-resume.
        if session_id == super::super::commands::active_session_id(self) {
            self.session_picker_overlay = None;
            self.session_picker_mode = SessionPickerMode::Resume;
            self.set_status_notice("Already in this session");
            return;
        }

        if crate::session_window::apply_resume_open_elsewhere(&session_id)
            == crate::session_window::OpenElsewhereOutcome::Moved
        {
            self.session_picker_overlay = None;
            self.session_picker_mode = SessionPickerMode::Resume;
            self.set_status_notice(format!("Brought {} here", name));
            return;
        }

        if targets.len() > 1 {
            self.push_display_message(DisplayMessage::system(format!(
                "Selected {} sessions; resuming {} in this terminal.",
                targets.len(),
                name
            )));
        }
        self.queue_prompt_history_resume(session_id);
        self.session_picker_overlay = None;
        self.session_picker_mode = SessionPickerMode::Resume;
        self.set_status_notice(format!("Switching → {}", name));
    }

    pub(super) fn handle_live_claude_takeover(&mut self, target: &ResumeTarget) -> bool {
        if super::super::commands_dispatch::ssh_local_action_blocked(self, "Local Claude takeover")
        {
            return false;
        }
        let ResumeTarget::ClaudeCodeSession { session_id, .. } = target else {
            self.push_display_message(DisplayMessage::error(
                "Live takeover is only available for Claude Code sessions.",
            ));
            return false;
        };
        let display_id = jcode_core::util::truncate_str(session_id, 8);
        self.set_status_notice(format!("Preparing Claude takeover → {display_id}"));

        let resolved = match crate::import::take_over_live_claude_session(target) {
            Ok(target) => target,
            Err(err) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Claude takeover failed: {err}"
                )));
                self.set_status_notice("Claude takeover did not complete");
                return false;
            }
        };
        let ResumeTarget::JcodeSession { session_id } = resolved else {
            self.push_display_message(DisplayMessage::error(
                "Claude takeover did not produce a Jcode session.",
            ));
            return false;
        };

        self.push_display_message(DisplayMessage::system(format!(
            "Claude Code exited and its transcript was prepared as {session_id}."
        )));
        self.queue_prompt_history_resume(session_id);
        self.session_picker_overlay = None;
        self.session_picker_mode = SessionPickerMode::Resume;
        self.set_status_notice(format!("Taking over Claude → {display_id}"));
        true
    }
}
