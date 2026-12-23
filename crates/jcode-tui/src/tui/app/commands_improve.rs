// Purpose: Start, resume and stop improvement and refactoring turns and report current todo status.
// Invariants: Persist the selected mode and queue synthetic input when a turn is already running.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_improve.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve/prompts.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_timing.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/commands_improve.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands/release.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// └── crates/jcode-tui/src/tui/app/commands_plan.rs
use super::commands::active_session_id;
use super::commands_review::{ImproveCommand, RefactorCommand};
use super::{App, DisplayMessage, ImproveMode, ProcessingStatus};
use crate::message::{ContentBlock, Message, Role};
use std::time::Instant;
mod prompts;
pub(super) use prompts::*;
fn current_mode_for(app: &App, predicate: impl Fn(ImproveMode) -> bool) -> Option<ImproveMode> {
    app.improve_mode
        .or_else(|| app.session.improve_mode.map(restore_improve_mode))
        .filter(|mode| predicate(*mode))
}

fn persist_improve_mode_local(app: &mut App, mode: Option<ImproveMode>) {
    app.improve_mode = mode;
    app.session.improve_mode = mode.map(session_improve_mode_for);
    let _ = app.session.save();
}

pub(super) fn start_synthetic_user_turn(app: &mut App, content: String) {
    app.commit_pending_streaming_assistant_message();
    app.add_provider_message(Message::user(&content));
    app.session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: content,
            cache_control: None,
        }],
    );
    let _ = app.session.save();

    app.is_processing = true;
    app.status = ProcessingStatus::Sending;
    app.clear_streaming_render_state();
    app.stream_buffer.clear();
    app.thought_line_inserted = false;
    app.thinking_prefix_emitted = false;
    app.thinking_buffer.clear();
    app.streaming_tool_calls.clear();
    app.batch_progress = None;
    app.begin_inline_turn_usage();
    app.processing_started = Some(Instant::now());
    app.start_visible_turn();
    app.pending_turn = true;
}

pub(super) fn interrupt_and_queue_synthetic_message(
    app: &mut App,
    content: String,
    status_notice: &str,
    display_notice: String,
) {
    app.cancel_requested = true;
    app.interleave_message = None;
    app.interleave_images.clear();
    app.pending_soft_interrupts.clear();
    app.pending_soft_interrupt_requests.clear();
    app.set_status_notice(status_notice);
    app.push_display_message(DisplayMessage::system(display_notice));
    app.queued_messages.push(content);
}

pub(super) fn format_improve_status(app: &App) -> String {
    let session_id = active_session_id(app);
    let todos = crate::todo::load_todos(&session_id).unwrap_or_default();
    let completed = todos.iter().filter(|t| t.status == "completed").count();
    let cancelled = todos.iter().filter(|t| t.status == "cancelled").count();
    let incomplete: Vec<_> = todos
        .iter()
        .filter(|t| t.status != "completed" && t.status != "cancelled")
        .collect();

    let phase = if app.is_processing {
        if current_mode_for(app, ImproveMode::is_improve).is_some() || !incomplete.is_empty() {
            "running"
        } else {
            "busy (no improve batch detected yet)"
        }
    } else if !incomplete.is_empty() {
        "paused / resumable"
    } else if completed > 0 || cancelled > 0 {
        "idle (last improve batch finished)"
    } else {
        "idle"
    };

    let mode = current_mode_for(app, ImproveMode::is_improve)
        .map(|mode| mode.status_label())
        .unwrap_or("not yet started in this session");

    let mut lines = vec![
        format!("Improve status: {}", phase),
        format!("Last requested mode: {}", mode),
        format!(
            "Todos: {} incomplete · {} completed · {} cancelled",
            incomplete.len(),
            completed,
            cancelled
        ),
    ];

    if !incomplete.is_empty() {
        lines.push(String::new());
        lines.push("Current improve batch:".to_string());
        for todo in incomplete.iter().take(5) {
            let icon = if todo.status == "in_progress" {
                "🔄"
            } else {
                "⬜"
            };
            lines.push(format!(
                "- {} [{}] {}{}",
                icon,
                todo.priority,
                todo.content,
                todo_confidence_suffix(todo)
            ));
        }
        if incomplete.len() > 5 {
            lines.push(format!("- …and {} more", incomplete.len() - 5));
        }
    } else {
        lines.push(String::new());
        lines.push("No current improve todo batch for this session.".to_string());
    }

    lines.push(String::new());
    lines.push("Use /improve to start/continue, /improve resume to continue the last saved mode, /improve plan for plan-only mode, or /improve stop to halt after a safe point.".to_string());
    lines.join("\n")
}

pub(super) fn format_refactor_status(app: &App) -> String {
    let session_id = active_session_id(app);
    let todos = crate::todo::load_todos(&session_id).unwrap_or_default();
    let completed = todos.iter().filter(|t| t.status == "completed").count();
    let cancelled = todos.iter().filter(|t| t.status == "cancelled").count();
    let incomplete: Vec<_> = todos
        .iter()
        .filter(|t| t.status != "completed" && t.status != "cancelled")
        .collect();

    let phase = if app.is_processing {
        if current_mode_for(app, ImproveMode::is_refactor).is_some() || !incomplete.is_empty() {
            "running"
        } else {
            "busy (no refactor batch detected yet)"
        }
    } else if !incomplete.is_empty() {
        "paused / resumable"
    } else if completed > 0 || cancelled > 0 {
        "idle (last refactor batch finished)"
    } else {
        "idle"
    };

    let mode = current_mode_for(app, ImproveMode::is_refactor)
        .map(|mode| mode.status_label())
        .unwrap_or("not yet started in this session");

    let mut lines = vec![
        format!("Refactor status: {}", phase),
        format!("Last requested mode: {}", mode),
        format!(
            "Todos: {} incomplete · {} completed · {} cancelled",
            incomplete.len(),
            completed,
            cancelled
        ),
    ];

    if !incomplete.is_empty() {
        lines.push(String::new());
        lines.push("Current refactor batch:".to_string());
        for todo in incomplete.iter().take(5) {
            let icon = if todo.status == "in_progress" {
                "🔄"
            } else {
                "⬜"
            };
            lines.push(format!(
                "- {} [{}] {}{}",
                icon,
                todo.priority,
                todo.content,
                todo_confidence_suffix(todo)
            ));
        }
        if incomplete.len() > 5 {
            lines.push(format!("- …and {} more", incomplete.len() - 5));
        }
    } else {
        lines.push(String::new());
        lines.push("No current refactor todo batch for this session.".to_string());
    }

    lines.push(String::new());
    lines.push("Use /refactor to start/continue, /refactor resume to continue the last saved mode, /refactor plan for plan-only mode, or /refactor stop to halt after a safe point.".to_string());
    lines.join("\n")
}

fn todo_confidence_suffix(todo: &crate::todo::TodoItem) -> String {
    match todo.confidence {
        Some(state) => format!(" · confidence {}", state.as_str()),
        None => " · confidence unknown".to_string(),
    }
}

pub(super) fn handle_improve_command_local(app: &mut App, command: ImproveCommand) {
    match command {
        ImproveCommand::Resume => {
            let session_id = active_session_id(app);
            let todos = crate::todo::load_todos(&session_id).unwrap_or_default();
            let incomplete: Vec<_> = todos
                .iter()
                .filter(|todo| todo.status != "completed" && todo.status != "cancelled")
                .collect();

            let mode = current_mode_for(app, ImproveMode::is_improve);
            let Some(mode) = mode else {
                app.push_display_message(DisplayMessage::system(
                    "No saved improve run found for this session. Use /improve or /improve plan to start one."
                        .to_string(),
                ));
                return;
            };

            persist_improve_mode_local(app, Some(mode));
            let prompt = build_improve_resume_prompt(mode, &incomplete);
            if app.is_processing {
                interrupt_and_queue_synthetic_message(
                    app,
                    prompt,
                    "Interrupting for /improve resume...",
                    improve_launch_notice(matches!(mode, ImproveMode::ImprovePlan), None, true),
                );
            } else {
                app.push_display_message(DisplayMessage::system(format!(
                    "♻️ Resuming {}...",
                    mode.status_label()
                )));
                start_synthetic_user_turn(app, prompt);
            }
        }
        ImproveCommand::Status => {
            app.push_display_message(DisplayMessage::system(format_improve_status(app)));
        }
        ImproveCommand::Stop => {
            let session_id = active_session_id(app);
            let todos = crate::todo::load_todos(&session_id).unwrap_or_default();
            let has_incomplete = todos
                .iter()
                .any(|todo| todo.status != "completed" && todo.status != "cancelled");

            if current_mode_for(app, ImproveMode::is_improve).is_none()
                && !app.is_processing
                && !has_incomplete
            {
                app.push_display_message(DisplayMessage::system(
                    "No active improve loop to stop. Use /improve to start one.".to_string(),
                ));
                return;
            }

            persist_improve_mode_local(app, None);
            let stop_prompt = improve_stop_prompt();
            if app.is_processing {
                interrupt_and_queue_synthetic_message(
                    app,
                    stop_prompt,
                    "Interrupting for /improve stop...",
                    improve_stop_notice(true),
                );
            } else {
                app.push_display_message(DisplayMessage::system(improve_stop_notice(false)));
                start_synthetic_user_turn(app, stop_prompt);
            }
        }
        ImproveCommand::Run { plan_only, focus } => {
            let mode = improve_mode_for(plan_only);
            persist_improve_mode_local(app, Some(mode));
            let prompt = build_improve_prompt(plan_only, focus.as_deref());
            if app.is_processing {
                interrupt_and_queue_synthetic_message(
                    app,
                    prompt,
                    if plan_only {
                        "Interrupting for /improve plan..."
                    } else {
                        "Interrupting for /improve..."
                    },
                    improve_launch_notice(plan_only, focus.as_deref(), true),
                );
            } else {
                app.push_display_message(DisplayMessage::system(improve_launch_notice(
                    plan_only,
                    focus.as_deref(),
                    false,
                )));
                start_synthetic_user_turn(app, prompt);
            }
        }
    }
}

pub(super) fn handle_refactor_command_local(app: &mut App, command: RefactorCommand) {
    match command {
        RefactorCommand::Resume => {
            let session_id = active_session_id(app);
            let todos = crate::todo::load_todos(&session_id).unwrap_or_default();
            let incomplete: Vec<_> = todos
                .iter()
                .filter(|todo| todo.status != "completed" && todo.status != "cancelled")
                .collect();

            let mode = current_mode_for(app, ImproveMode::is_refactor);
            let Some(mode) = mode else {
                app.push_display_message(DisplayMessage::system(
                    "No saved refactor run found for this session. Use /refactor or /refactor plan to start one."
                        .to_string(),
                ));
                return;
            };

            persist_improve_mode_local(app, Some(mode));
            let prompt = build_refactor_resume_prompt(mode, &incomplete);
            if app.is_processing {
                interrupt_and_queue_synthetic_message(
                    app,
                    prompt,
                    "Interrupting for /refactor resume...",
                    refactor_launch_notice(matches!(mode, ImproveMode::RefactorPlan), None, true),
                );
            } else {
                app.push_display_message(DisplayMessage::system(format!(
                    "♻️ Resuming {}...",
                    mode.status_label()
                )));
                start_synthetic_user_turn(app, prompt);
            }
        }
        RefactorCommand::Status => {
            app.push_display_message(DisplayMessage::system(format_refactor_status(app)));
        }
        RefactorCommand::Stop => {
            let session_id = active_session_id(app);
            let todos = crate::todo::load_todos(&session_id).unwrap_or_default();
            let has_incomplete = todos
                .iter()
                .any(|todo| todo.status != "completed" && todo.status != "cancelled");

            if current_mode_for(app, ImproveMode::is_refactor).is_none()
                && !app.is_processing
                && !has_incomplete
            {
                app.push_display_message(DisplayMessage::system(
                    "No active refactor loop to stop. Use /refactor to start one.".to_string(),
                ));
                return;
            }

            persist_improve_mode_local(app, None);
            let stop_prompt = refactor_stop_prompt();
            if app.is_processing {
                interrupt_and_queue_synthetic_message(
                    app,
                    stop_prompt,
                    "Interrupting for /refactor stop...",
                    refactor_stop_notice(true),
                );
            } else {
                app.push_display_message(DisplayMessage::system(refactor_stop_notice(false)));
                start_synthetic_user_turn(app, stop_prompt);
            }
        }
        RefactorCommand::Run { plan_only, focus } => {
            let mode = refactor_mode_for(plan_only);
            persist_improve_mode_local(app, Some(mode));
            let prompt = build_refactor_prompt(plan_only, focus.as_deref());
            if app.is_processing {
                interrupt_and_queue_synthetic_message(
                    app,
                    prompt,
                    if plan_only {
                        "Interrupting for /refactor plan..."
                    } else {
                        "Interrupting for /refactor..."
                    },
                    refactor_launch_notice(plan_only, focus.as_deref(), true),
                );
            } else {
                app.push_display_message(DisplayMessage::system(refactor_launch_notice(
                    plan_only,
                    focus.as_deref(),
                    false,
                )));
                start_synthetic_user_turn(app, prompt);
            }
        }
    }
}
