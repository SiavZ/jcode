// Purpose: Show the session picker and resume the chosen sessions.
// Invariants: Without a supported terminal emulator the resume commands are printed.
// Outbound module/file tree:
// src/cli/tui_launch/session_picker.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/session_window.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/output_style.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_move.rs
// ├── src/cli/tui_launch.rs
// └── src/cli/tui_launch/cloud_resume.rs
use anyhow::Result;
use std::process::Command as ProcessCommand;

use super::cloud_resume::{cloud_resume_target_args, resume_target_cloud_handoff};
use super::{resumed_window_title, spawn_resume_in_new_terminal};
use crate::cli::cloud_move;
use crate::{build, session, tui};

/// Binary a session picker launches its selection with. A picker window can
/// sit open for hours while builds move on, and `current_exe()` is the frozen
/// versioned binary it started from. Resume onto the active channel instead,
/// the same candidate reload uses, so stale pickers do not revive old builds.
fn picker_resume_exe() -> Result<std::path::PathBuf> {
    match build::client_update_candidate(false) {
        Some((exe, _)) => Ok(exe),
        None => Ok(std::env::current_exe()?),
    }
}

pub fn list_sessions() -> Result<()> {
    fn build_resume_target_command(
        exe: &std::path::Path,
        target: &jcode_tui_session_picker::ResumeTarget,
    ) -> (std::path::PathBuf, Vec<String>) {
        if let Some(args) = cloud_resume_target_args(target) {
            return (exe.to_path_buf(), args);
        }
        match target {
            jcode_tui_session_picker::ResumeTarget::JcodeSession { session_id } => (
                exe.to_path_buf(),
                vec!["--resume".to_string(), session_id.clone()],
            ),
            jcode_tui_session_picker::ResumeTarget::ClaudeCodeSession { session_id, .. } => (
                exe.to_path_buf(),
                vec![
                    "--resume".to_string(),
                    crate::import::imported_claude_code_session_id(session_id),
                ],
            ),
            jcode_tui_session_picker::ResumeTarget::CodexSession { session_id, .. } => (
                exe.to_path_buf(),
                vec![
                    "--resume".to_string(),
                    crate::import::imported_codex_session_id(session_id),
                ],
            ),
            jcode_tui_session_picker::ResumeTarget::PiSession { session_path } => (
                exe.to_path_buf(),
                vec![
                    "--resume".to_string(),
                    crate::import::imported_pi_session_id(session_path),
                ],
            ),
            jcode_tui_session_picker::ResumeTarget::OpenCodeSession { session_id, .. } => (
                exe.to_path_buf(),
                vec![
                    "--resume".to_string(),
                    crate::import::imported_opencode_session_id(session_id),
                ],
            ),
            jcode_tui_session_picker::ResumeTarget::CursorSession { session_id, .. } => (
                exe.to_path_buf(),
                vec![
                    "--resume".to_string(),
                    crate::import::imported_cursor_session_id(session_id),
                ],
            ),
        }
    }

    fn command_display(program: &std::path::Path, args: &[String]) -> String {
        std::iter::once(program.to_string_lossy().to_string())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn spawn_target_in_new_terminal(
        target: &jcode_tui_session_picker::ResumeTarget,
        exe: &std::path::Path,
        cwd: &std::path::Path,
    ) -> Result<bool> {
        let (program, args) = build_resume_target_command(exe, target);
        let title = match target {
            jcode_tui_session_picker::ResumeTarget::JcodeSession { session_id } => {
                resumed_window_title(session_id)
            }
            jcode_tui_session_picker::ResumeTarget::ClaudeCodeSession { session_id, .. } => {
                format!("🧵 Claude Code {}", &session_id[..session_id.len().min(8)])
            }
            jcode_tui_session_picker::ResumeTarget::CodexSession { session_id, .. } => {
                format!("🧠 Codex {}", &session_id[..session_id.len().min(8)])
            }
            jcode_tui_session_picker::ResumeTarget::PiSession { session_path } => {
                format!(
                    "π Pi {}",
                    std::path::Path::new(session_path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("session")
                )
            }
            jcode_tui_session_picker::ResumeTarget::OpenCodeSession { session_id, .. } => {
                format!("◌ OpenCode {}", &session_id[..session_id.len().min(8)])
            }
            jcode_tui_session_picker::ResumeTarget::CursorSession { session_id, .. } => {
                format!("▮ Cursor {}", &session_id[..session_id.len().min(8)])
            }
        };
        let title = crate::output_style::terminal_text(&title).into_owned();
        let remote = args.iter().any(|arg| arg == "--ssh");
        let mut command = crate::terminal_launch::TerminalCommand::new(program, args).title(title);
        if remote {
            command = command
                .spawn_env("JCODE_CLOUD_CONTINUE_MESSAGE", "")
                .spawn_env("JCODE_CLOUD_HANDOFF_PREVIEW_SESSION", "");
        }
        crate::terminal_launch::spawn_command_in_new_terminal(&command, cwd)
    }

    /// Apply `display.resume_open_elsewhere`. True when the session's existing
    /// window was brought here, so no new client should attach.
    fn moved_existing_window(target: &jcode_tui_session_picker::ResumeTarget) -> bool {
        let jcode_tui_session_picker::ResumeTarget::JcodeSession { session_id } = target else {
            return false;
        };
        crate::session_window::apply_resume_open_elsewhere(session_id)
            == crate::session_window::OpenElsewhereOutcome::Moved
    }

    match tui::session_picker::pick_session()? {
        Some(tui::session_picker::PickerResult::TakeOverClaude(target)) => {
            let resolved_target = crate::import::take_over_live_claude_session(&target)?;
            if let Some(handoff) = resume_target_cloud_handoff(&resolved_target) {
                return cloud_move::exec_handoff(handoff);
            }
            let jcode_tui_session_picker::ResumeTarget::JcodeSession { session_id } =
                &resolved_target
            else {
                anyhow::bail!("Claude takeover did not produce a Jcode session");
            };
            let exe = picker_resume_exe()?;
            let mut session_cwd = std::env::current_dir()?;
            if let Ok(sess) = session::Session::load(session_id)
                && let Some(dir) = sess.working_dir.as_deref()
                && std::path::Path::new(dir).is_dir()
            {
                session_cwd = std::path::PathBuf::from(dir);
            }
            let (program, args) = build_resume_target_command(&exe, &resolved_target);
            let err = crate::platform::replace_process(
                ProcessCommand::new(&program)
                    .args(&args)
                    .current_dir(session_cwd),
            );
            Err(anyhow::anyhow!("Failed to exec {:?}: {}", program, err))
        }
        Some(
            tui::session_picker::PickerResult::Selected(targets)
            | tui::session_picker::PickerResult::SelectedInCurrentTerminal(targets),
        ) => {
            let exe = picker_resume_exe()?;
            let cwd = std::env::current_dir()?;

            if targets.len() == 1 {
                let target = &targets[0];
                let resolved_target = crate::import::resolve_resume_target_to_jcode(target)?;
                if let Some(handoff) = resume_target_cloud_handoff(&resolved_target) {
                    return cloud_move::exec_handoff(handoff);
                }
                let mut session_cwd = cwd.clone();
                if let jcode_tui_session_picker::ResumeTarget::JcodeSession { session_id } =
                    &resolved_target
                    && let Ok(sess) = session::Session::load(session_id)
                    && let Some(dir) = sess.working_dir.as_deref()
                    && std::path::Path::new(dir).is_dir()
                {
                    session_cwd = std::path::PathBuf::from(dir);
                }
                if moved_existing_window(&resolved_target) {
                    return Ok(());
                }
                let (program, args) = build_resume_target_command(&exe, &resolved_target);
                let err = crate::platform::replace_process(
                    ProcessCommand::new(&program)
                        .args(&args)
                        .current_dir(session_cwd),
                );

                Err(anyhow::anyhow!("Failed to exec {:?}: {}", program, err))
            } else {
                let mut spawned = 0usize;
                let mut warned_no_terminal = false;

                for target in targets {
                    let resolved_target =
                        match crate::import::resolve_resume_target_to_jcode(&target) {
                            Ok(target) => target,
                            Err(e) => {
                                eprintln!("Failed to import selected session: {}", e);
                                continue;
                            }
                        };
                    let mut session_cwd = cwd.clone();
                    if let jcode_tui_session_picker::ResumeTarget::JcodeSession { session_id } =
                        &resolved_target
                        && let Ok(sess) = session::Session::load(session_id)
                        && let Some(dir) = sess.working_dir.as_deref()
                        && std::path::Path::new(dir).is_dir()
                    {
                        session_cwd = std::path::PathBuf::from(dir);
                    }

                    if moved_existing_window(&resolved_target) {
                        spawned += 1;
                        continue;
                    }
                    match spawn_target_in_new_terminal(&resolved_target, &exe, &session_cwd) {
                        Ok(true) => spawned += 1,
                        Ok(false) => {
                            if !warned_no_terminal {
                                eprintln!(
                                    "No supported terminal emulator found. Run these commands manually:"
                                );
                                warned_no_terminal = true;
                            }
                            let (program, args) =
                                build_resume_target_command(&exe, &resolved_target);
                            eprintln!("  {}", command_display(&program, &args));
                        }
                        Err(e) => {
                            eprintln!("Failed to spawn selected session: {}", e);
                        }
                    }
                }

                if spawned == 0 && warned_no_terminal {
                    return Ok(());
                }

                if spawned == 0 {
                    anyhow::bail!("Failed to spawn any selected sessions");
                }

                Ok(())
            }
        }
        Some(tui::session_picker::PickerResult::SelectedInNewTerminal(targets)) => {
            let exe = picker_resume_exe()?;
            let cwd = std::env::current_dir()?;
            let mut spawned = 0usize;
            let mut warned_no_terminal = false;

            for target in targets {
                let resolved_target = match crate::import::resolve_resume_target_to_jcode(&target) {
                    Ok(target) => target,
                    Err(e) => {
                        eprintln!("Failed to import selected session: {}", e);
                        continue;
                    }
                };
                let mut session_cwd = cwd.clone();
                if let jcode_tui_session_picker::ResumeTarget::JcodeSession { session_id } =
                    &resolved_target
                    && let Ok(sess) = session::Session::load(session_id)
                    && let Some(dir) = sess.working_dir.as_deref()
                    && std::path::Path::new(dir).is_dir()
                {
                    session_cwd = std::path::PathBuf::from(dir);
                }

                if moved_existing_window(&resolved_target) {
                    spawned += 1;
                    continue;
                }
                match spawn_target_in_new_terminal(&resolved_target, &exe, &session_cwd) {
                    Ok(true) => spawned += 1,
                    Ok(false) => {
                        if !warned_no_terminal {
                            eprintln!(
                                "No supported terminal emulator found. Run these commands manually:"
                            );
                            warned_no_terminal = true;
                        }
                        let (program, args) = build_resume_target_command(&exe, &resolved_target);
                        eprintln!("  {}", command_display(&program, &args));
                    }
                    Err(e) => {
                        eprintln!("Failed to spawn selected session: {}", e);
                    }
                }
            }

            if spawned == 0 && warned_no_terminal {
                return Ok(());
            }

            if spawned == 0 {
                anyhow::bail!("Failed to spawn any selected sessions");
            }

            Ok(())
        }
        Some(tui::session_picker::PickerResult::RestoreCrashedGroup(session_ids)) => {
            let recovered = session::recover_crashed_sessions_by_ids(&session_ids)?;
            if recovered.is_empty() {
                eprintln!("No crashed sessions found in the selected restore group.");
                return Ok(());
            }

            eprintln!(
                "Recovered {} crashed session(s) from the selected restore group.",
                recovered.len()
            );

            let exe = picker_resume_exe()?;
            let cwd = std::env::current_dir()?;
            let mut spawned = 0usize;
            let mut warned_no_terminal = false;

            for session_id in recovered {
                let mut session_cwd = cwd.clone();
                if let Ok(sess) = session::Session::load(&session_id)
                    && let Some(dir) = sess.working_dir.as_deref()
                    && std::path::Path::new(dir).is_dir()
                {
                    session_cwd = std::path::PathBuf::from(dir);
                }

                match spawn_resume_in_new_terminal(&exe, &session_id, &session_cwd) {
                    Ok(true) => {
                        spawned += 1;
                    }
                    Ok(false) => {
                        if !warned_no_terminal {
                            eprintln!(
                                "No supported terminal emulator found. Run these commands manually:"
                            );
                            warned_no_terminal = true;
                        }
                        eprintln!("  jcode --resume {}", session_id);
                    }
                    Err(e) => {
                        eprintln!("Failed to spawn session {}: {}", session_id, e);
                    }
                }
            }

            if spawned == 0 && warned_no_terminal {
                return Ok(());
            }

            if spawned == 0 {
                anyhow::bail!("Failed to spawn any recovered sessions");
            }

            Ok(())
        }
        None
        | Some(tui::session_picker::PickerResult::StartNewSession)
        | Some(tui::session_picker::PickerResult::ReviewRecentProject) => {
            eprintln!("No session selected.");
            Ok(())
        }
    }
}
