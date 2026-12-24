// Purpose: Expose slash handlers, prepare compacted child sessions and manage terminal ownership for editors.
// Invariants: Remove parent task dependencies from transferred todos and reclaim the terminal before restoring input modes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/agents.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands/display.rs
// ├── crates/jcode-tui/src/tui/app/commands/goals.rs
// ├── crates/jcode-tui/src/tui/app/commands/help.rs
// ├── crates/jcode-tui/src/tui/app/commands/interactive_editor_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands/metadata.rs
// ├── crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands/release.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/commands_auto_poke_errors.rs
// ├── crates/jcode-tui/src/tui/app/commands_compact.rs
// ├── crates/jcode-tui/src/tui/app/commands_feedback.rs
// ├── crates/jcode-tui/src/tui/app/commands_git_status.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve.rs
// ├── crates/jcode-tui/src/tui/app/commands_manual_subagent.rs
// ├── crates/jcode-tui/src/tui/app/commands_metadata_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands_plan.rs
// ├── crates/jcode-tui/src/tui/app/commands_release_prompts.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/commands_tests.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/provider_recovery_status_tests.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/agents.rs
// ├── crates/jcode-tui/src/tui/app/commands/interactive_editor_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/prepared_handoff.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter/slash_input.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/planning_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/review_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/workflow_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick/idle.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups/idle_send.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/tests/auto_poke_cycles/finished_cycles.rs
// ├── crates/jcode-tui/src/tui/app/tests/background_todo_dependencies.rs
// ├── crates/jcode-tui/src/tui/app/tests/clear_runtime_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/release_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/daemon_poke.rs
// ├── crates/jcode-tui/src/tui/app/tests/merge_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/overnight_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/local_submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_02.rs
// └── crates/jcode-tui/src/tui/app/tests/swarm_plan_reset_tests.rs
#[path = "commands_git_status.rs"]
mod git_status;
use git_status::{build_git_status_message_for_dir, git_command_repo_dir};

#[path = "commands_release_prompts.rs"]
mod release_prompts;
pub(super) use release_prompts::*;
#[path = "commands_feedback.rs"]
mod feedback;
pub(super) use feedback::handle_feedback_command;
#[path = "commands_compact.rs"]
mod compact;
pub(super) use compact::{compact_args, handle_compact_command, handle_remote_compact_command};
#[path = "commands_manual_subagent.rs"]
mod manual_subagent;
pub(super) use manual_subagent::*;

pub(super) use super::commands_improve::{
    build_improve_prompt, build_improve_resume_prompt, build_refactor_prompt,
    build_refactor_resume_prompt, format_improve_status, format_refactor_status,
    handle_improve_command_local, handle_refactor_command_local, improve_launch_notice,
    improve_mode_for, improve_stop_notice, improve_stop_prompt, parse_improve_command,
    parse_refactor_command, refactor_launch_notice, refactor_mode_for, refactor_stop_notice,
    refactor_stop_prompt, restore_improve_mode, session_improve_mode_for,
};
pub(super) use super::commands_plan::{
    build_plan_prompt, handle_plan_command_local, parse_plan_command, plan_launch_notice,
};
#[cfg(test)]
pub(super) use super::commands_review::queue_autojudge_remote;
pub(super) use super::commands_review::{
    ImproveCommand, ManualSubagentSpec, RefactorCommand, autojudge_status_message,
    autoreview_status_message, build_autojudge_startup_message, build_autoreview_startup_message,
    build_judge_startup_message, build_review_startup_message, current_autojudge_model_override,
    current_autoreview_model_override, current_feedback_target_session_id,
    current_judge_model_override, current_review_model_override, handle_autojudge_command_local,
    handle_autoreview_command_local, handle_judge_command_local, handle_observe_command,
    handle_review_command_local, launch_forked_session_local, launch_prompt_in_new_session_local,
    maybe_trigger_autojudge_local, maybe_trigger_autoreview_local,
    preferred_one_shot_review_override, prepare_review_spawned_session, queue_review_spawn_remote,
    reset_current_session,
};
pub(super) use super::todos_view::handle_todos_view_command;
use super::{App, DisplayMessage, ProcessingStatus};
use crate::bus::{Bus, BusEvent, GitStatusCompleted, ManualToolCompleted, ToolEvent, ToolStatus};
use crate::id;
use crate::message::{ContentBlock, Message, Role};
use std::path::PathBuf;
use std::time::Instant;
#[path = "commands_auto_poke_errors.rs"]
mod auto_poke_errors;
pub(super) use auto_poke_errors::{
    is_auto_poke_connectivity_error, is_fatal_model_endpoint_error,
    is_non_retryable_auto_poke_error,
};
mod poke;
pub(super) use poke::*;
mod help;
pub(super) use help::*;
mod ssh;
pub(super) use ssh::*;
mod navigation;
pub(super) use navigation::*;
mod session;
pub(super) use session::*;
mod metadata;
mod release;
pub(super) use release::*;
mod goals;
pub(super) use goals::*;
mod display;
pub(super) use display::*;
mod agents;
pub(super) use agents::*;
mod settings;
pub(super) use settings::*;

mod context;
pub(super) use context::*;

pub(super) fn transfer_pause_message() -> String {
    "Transfer requested. Please pause after the current step, update the todo list if needed, and stop so work can continue in the transferred session."
        .to_string()
}

fn transfer_active_messages(session: &crate::session::Session) -> Vec<Message> {
    let start = session
        .compaction
        .as_ref()
        .map(|state| state.compacted_count.min(session.messages.len()))
        .unwrap_or(0);
    session.messages[start..]
        .iter()
        .map(crate::session::StoredMessage::to_message)
        .collect()
}

pub(super) fn create_transfer_session_from_parent(
    parent_session_id: &str,
    parent: &crate::session::Session,
    compaction: Option<crate::session::StoredCompactionState>,
) -> anyhow::Result<(String, String)> {
    let mut child = crate::session::Session::create(Some(parent_session_id.to_string()), None);
    child.messages.clear();
    child.compaction = compaction.map(std::sync::Arc::new);
    child.system_prompt = parent.system_prompt.clone();
    child.agent_profile = parent.agent_profile.clone();
    child.tool_allowlist = parent.tool_allowlist.clone();
    child.working_dir = parent.working_dir.clone();
    child.model = parent.model.clone();
    child.provider_key = parent.provider_key.clone();
    child.subagent_model = parent.subagent_model.clone();
    child.improve_mode = parent.improve_mode;
    child.autoreview_enabled = parent.autoreview_enabled;
    child.autojudge_enabled = parent.autojudge_enabled;
    child.is_canary = parent.is_canary;
    child.testing_build = parent.testing_build.clone();
    child.status = crate::session::SessionStatus::Closed;
    child.provider_session_id = None;
    child.save()?;
    crate::todo::copy_fork_todo_state(parent_session_id, &child.id)?;
    Ok((child.id.clone(), child.display_name().to_string()))
}

async fn prepare_transfer_session_local(
    parent: crate::session::Session,
    provider: std::sync::Arc<dyn crate::provider::Provider>,
) -> anyhow::Result<super::PreparedTransferSession> {
    let compaction = crate::compaction::build_transfer_compaction_state(
        provider,
        transfer_active_messages(&parent),
        parent.compaction.as_deref().cloned(),
    )
    .await?;
    let (session_id, session_name) =
        create_transfer_session_from_parent(parent.id.as_str(), &parent, compaction)?;
    Ok(super::PreparedTransferSession {
        session_id,
        session_name,
    })
}

pub(super) fn start_local_transfer_prepare(app: &mut App) -> anyhow::Result<()> {
    if app.pending_local_transfer.is_some() {
        return Ok(());
    }

    let parent = app.session.clone();
    let provider = app.provider.fork();
    let (tx, rx) = std::sync::mpsc::channel();
    app.pending_local_transfer = Some(super::PendingLocalTransfer { receiver: rx });

    tokio::spawn(async move {
        let result = prepare_transfer_session_local(parent, provider).await;
        let _ = tx.send(result);
    });

    Ok(())
}

pub(super) fn poll_local_transfer_prepare(app: &mut App) -> bool {
    let recv_result = {
        let Some(pending) = app.pending_local_transfer.as_ref() else {
            return false;
        };
        pending.receiver.try_recv()
    };

    match recv_result {
        Ok(result) => {
            app.pending_local_transfer = None;
            app.pending_transfer_request = false;
            match result {
                Ok(prepared) => {
                    let exe = super::launch_client_executable();
                    let cwd = crate::session::Session::load(&prepared.session_id)
                        .ok()
                        .and_then(|session| session.working_dir)
                        .map(std::path::PathBuf::from)
                        .filter(|path| path.is_dir())
                        .or_else(|| std::env::current_dir().ok())
                        .unwrap_or_else(|| std::path::PathBuf::from("."));
                    let socket = jcode_env::var("JCODE_SOCKET").ok();
                    match super::spawn_in_new_terminal(
                        &exe,
                        &prepared.session_id,
                        &cwd,
                        socket.as_deref(),
                    ) {
                        Ok(true) => {
                            app.push_display_message(DisplayMessage::system(format!(
                                "↗ Transfer launched in {}.",
                                prepared.session_name
                            )));
                            app.set_status_notice("Transfer launched");
                        }
                        Ok(false) => {
                            app.push_display_message(DisplayMessage::system(format!(
                                "↗ Transfer session {} created.\n\nNo terminal was opened automatically. Resume manually:\n\n  jcode --resume {}",
                                prepared.session_name, prepared.session_id
                            )));
                            app.set_status_notice("Transfer session created");
                        }
                        Err(error) => {
                            app.push_display_message(DisplayMessage::error(format!(
                                "Transfer session {} was created but failed to open a window: {}\n\nResume manually: jcode --resume {}",
                                prepared.session_name, error, prepared.session_id
                            )));
                            app.set_status_notice("Transfer open failed");
                        }
                    }
                }
                Err(error) => {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to prepare transfer session: {}",
                        error
                    )));
                    app.set_status_notice("Transfer failed");
                }
            }
            true
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => false,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            app.pending_local_transfer = None;
            app.pending_transfer_request = false;
            app.push_display_message(DisplayMessage::error(
                "Transfer preparation failed before returning a result.".to_string(),
            ));
            app.set_status_notice("Transfer failed");
            true
        }
    }
}

pub(super) fn maybe_begin_pending_local_transfer(app: &mut App) -> bool {
    if app.is_remote || app.is_processing || !app.pending_transfer_request {
        return false;
    }
    if app.pending_local_transfer.is_some() {
        return false;
    }

    match start_local_transfer_prepare(app) {
        Ok(()) => {
            app.push_display_message(DisplayMessage::system(
                "Preparing transferred session with compacted context...".to_string(),
            ));
            app.set_status_notice("Preparing transfer");
        }
        Err(error) => {
            app.pending_transfer_request = false;
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to start transfer preparation: {}",
                error
            )));
            app.set_status_notice("Transfer failed");
        }
    }
    true
}

pub(super) fn handle_transfer_command_local(app: &mut App) {
    if app.pending_transfer_request || app.pending_local_transfer.is_some() {
        app.push_display_message(DisplayMessage::system(
            "A transfer is already pending.".to_string(),
        ));
        app.set_status_notice("Transfer already pending");
        return;
    }

    app.pending_transfer_request = true;
    if app.is_processing {
        app.interleave_message = Some(transfer_pause_message());
        app.interleave_images.clear();
        app.push_display_message(DisplayMessage::system(
            "Queued /transfer. The current session will be asked to pause, then the compacted handoff will open in a new window."
                .to_string(),
        ));
        app.set_status_notice("Transfer queued after current turn");
    } else {
        let _ = maybe_begin_pending_local_transfer(app);
    }
}
/// Run a terminal editor without letting it fight Jcode's raw-mode event loop.
///
/// Interactive editors need the primary screen and cooked input. Spawning one
/// while the TUI keeps ownership of the terminal causes arrow-key escape
/// sequences and editor output to be consumed/rendered by both processes.
fn run_interactive_editor(
    command: &mut std::process::Command,
) -> std::io::Result<std::process::ExitStatus> {
    run_interactive_editor_with(
        command,
        suspend_terminal_for_editor,
        resume_terminal_after_editor,
    )
}

fn run_interactive_editor_with(
    command: &mut std::process::Command,
    suspend: impl FnOnce(),
    resume: impl FnOnce(),
) -> std::io::Result<std::process::ExitStatus> {
    suspend();
    // Publish only after the restores completed. The flag must never be
    // observable while jcode's own modes are still armed: a termination
    // signal firing mid-suspend would skip its cleanup and leave the shell in
    // raw mode (greptile #4230626960). While the disable writes are in flight
    // the flag is still false, so a signal in that window restores everything;
    // the flag is then published under the same kitty state lock the signal
    // cleanup takes, so cleanup either sees the completed handoff or runs in
    // full.
    crate::tui::publish_editor_terminal_handoff();
    let result = command.status();
    // Reclaim before resume re-arms our modes: while the flag is still set a
    // termination signal skips its cleanup, which must only happen while the
    // editor really is the one controlling the tty.
    crate::tui::reclaim_editor_terminal_handoff();
    // A termination signal that skipped its cleanup while the editor owned
    // the terminal recorded termination under the kitty state lock before
    // this reclaim ran, and the process is exiting. The reclaim leaves
    // ownership set in that case; re-arming modes now would leave them
    // enabled on the shell after death because no further cleanup runs
    // (greptile #4232838288), so skip the resume entirely.
    if crate::tui::editor_owns_terminal() {
        return result;
    }
    resume();
    result
}

fn suspend_terminal_for_editor() {
    use crossterm::event::{DisableBracketedPaste, DisableFocusChange, DisableMouseCapture};

    // The caller publishes the handoff only after this function returns, so a
    // termination signal firing between these restores and the publication
    // runs a full cleanup instead of skipping one (greptile #4230626960).
    //
    // These commands are safe even when a mode was not enabled. Disable them
    // before leaving the alternate screen so the child receives normal input.
    let _ = crossterm::execute!(
        std::io::stdout(),
        DisableBracketedPaste,
        DisableFocusChange,
        DisableMouseCapture
    );
    crate::tui::disable_keyboard_enhancement();
    jcode_tui_style::restore_terminal_quietly();
}

fn resume_terminal_after_editor() {
    // Keep modes off if the editor still owns the handoff during shutdown
    // (#4232838288); re-enabling them would leave the shell in TUI mode.
    if crate::tui::editor_owns_terminal() {
        return;
    }
    // Handoff was reclaimed, so termination signals now run full cleanup.
    // Re-enter the TUI; the existing Terminal redraws on the next iteration.
    if let Err(error) = jcode_tui_style::init_terminal() {
        crate::logging::warn(&format!(
            "failed to re-enter the TUI after the editor: {error}"
        ));
    }
    let policy = crate::perf::tui_policy();
    let _ = crate::tui::reapply_terminal_modes_to(
        &mut std::io::stdout(),
        policy.enable_mouse_capture,
        policy.enable_keyboard_enhancement,
        policy.enable_focus_change,
    );
}

#[cfg(all(test, unix))]
#[path = "commands/interactive_editor_tests.rs"]
mod interactive_editor_tests;
#[cfg(test)]
#[path = "commands_metadata_tests.rs"]
mod metadata_tests;
#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "provider_recovery_status_tests.rs"]
mod provider_recovery_status_tests;
