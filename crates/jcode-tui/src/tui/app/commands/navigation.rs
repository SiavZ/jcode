// Purpose: Handle /btw, /fork, /split, /catchup, /back, /git and /transcript, and apply completed background git status results.
// Invariants: Catch up and back require a remote idle session, and git status results for another session are dropped.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/catchup.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands_git_status.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// └── external: std [runtime]
use super::*;

pub(super) fn handle_btw_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/btw" && !trimmed.starts_with("/btw ") {
        return false;
    }

    let question = trimmed.strip_prefix("/btw").unwrap_or("").trim();
    if question.is_empty() {
        app.push_display_message(DisplayMessage::error("Usage: /btw <question>".to_string()));
        return true;
    }

    fork_session_with_prompt_local(app, Some(question));
    true
}

/// `/fork [prompt]` and `/split`: fork the current session into a new window.
/// With a prompt, the forked session starts by answering it.
pub(super) fn handle_fork_command(app: &mut App, trimmed: &str) -> bool {
    let rest = if trimmed == "/fork" || trimmed == "/split" {
        ""
    } else if let Some(rest) = trimmed.strip_prefix("/fork ") {
        rest
    } else {
        return false;
    };

    let prompt = rest.trim();
    fork_session_with_prompt_local(app, (!prompt.is_empty()).then_some(prompt));
    true
}

/// Fork the current session (like `/split`) and, when given, deliver `prompt`
/// as the first message of the forked session. Shared by `/btw <question>`,
/// `/fork [prompt]`, and `/split`.
pub(in crate::tui::app) fn fork_session_with_prompt_local(app: &mut App, prompt: Option<&str>) {
    // Images attached to the input belong to the prompt being forked off, so
    // they travel with it instead of lingering on the parent's next message.
    let images = if prompt.is_some() {
        app.take_pending_image_payloads()
    } else {
        Vec::new()
    };
    let staged = prompt.map(|prompt| (prompt.to_string(), images.clone()));
    if let Err(error) = launch_forked_session_local(app, staged) {
        if !images.is_empty() {
            app.pending_images = images;
            app.ensure_input_image_markers();
        }
        app.push_display_message(DisplayMessage::error(format!(
            "Failed to fork session: {}",
            error
        )));
        app.set_status_notice("Fork failed");
    }
}

fn load_catchup_candidates(app: &App) -> Vec<crate::tui::session_picker::SessionInfo> {
    let current_session_id = active_session_id(app);
    crate::tui::session_picker::load_sessions()
        .unwrap_or_else(|_| Vec::new())
        .into_iter()
        .filter(|session| session.id != current_session_id && session.needs_catchup)
        .collect()
}

pub(super) fn handle_catchup_command(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/catchup") {
        return false;
    }
    if !app.is_remote {
        app.push_display_message(DisplayMessage::error(
            "/catchup currently requires a connected shared server session.".to_string(),
        ));
        return true;
    }

    let rest = trimmed.strip_prefix("/catchup").unwrap_or("").trim();
    match rest {
        "" | "list" | "show" => {
            app.open_catchup_picker();
            true
        }
        "next" => {
            if app.is_processing {
                app.set_status_notice("Finish current work before Catch Up");
                return true;
            }
            let candidates = load_catchup_candidates(app);
            let total = candidates.len();
            let Some(target) = candidates.first() else {
                app.push_display_message(DisplayMessage::system(
                    "No sessions currently need catch up.".to_string(),
                ));
                app.set_status_notice("Catch Up: none waiting");
                return true;
            };

            let source_session_id = active_session_id(app);
            let target_name = crate::id::extract_session_name(&target.id)
                .map(|name| name.to_string())
                .unwrap_or_else(|| target.id.clone());
            app.queue_catchup_resume(
                target.id.clone(),
                Some(source_session_id),
                Some((1, total)),
                true,
            );
            app.push_display_message(DisplayMessage::system(format!(
                "Queued Catch Up for {}.",
                target_name,
            )));
            app.set_status_notice(format!("Catch Up → {}", target_name));
            true
        }
        _ => {
            app.push_display_message(DisplayMessage::error(
                "Usage: /catchup [next|list]".to_string(),
            ));
            true
        }
    }
}

pub(super) fn handle_back_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/back" {
        return false;
    }
    if !app.is_remote {
        app.push_display_message(DisplayMessage::error(
            "/back currently requires a connected shared server session.".to_string(),
        ));
        return true;
    }
    if app.is_processing {
        app.set_status_notice("Finish current work before going back");
        return true;
    }
    let Some(target) = app.pop_catchup_return_target() else {
        app.push_display_message(DisplayMessage::system(
            "No previous Catch Up session is available.".to_string(),
        ));
        app.set_status_notice("Back: empty");
        return true;
    };

    let target_name = crate::id::extract_session_name(&target)
        .map(|name| name.to_string())
        .unwrap_or_else(|| target.clone());
    app.queue_catchup_resume(target, None, None, false);
    app.push_display_message(DisplayMessage::system(format!(
        "Queued return to {}.",
        target_name,
    )));
    app.set_status_notice(format!("Back → {}", target_name));
    true
}

pub(super) fn handle_git_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/git" && trimmed != "/git status" {
        if trimmed.starts_with("/git ") {
            app.push_display_message(DisplayMessage::error(
                "Usage: /git or /git status".to_string(),
            ));
            return true;
        }
        return false;
    }

    let session_id = active_session_id(app);
    match git_command_repo_dir(app) {
        Ok(repo_dir) => {
            app.set_status_notice("Git status loading...");
            std::thread::spawn(move || {
                let result = build_git_status_message_for_dir(repo_dir);
                Bus::global().publish(BusEvent::GitStatusCompleted(GitStatusCompleted {
                    session_id,
                    result,
                }));
            });
        }
        Err(error) => app.push_display_message(DisplayMessage::error(error)),
    }
    true
}

fn transcript_opened_message(path: &std::path::Path) -> String {
    format!("Opened transcript file:\n\n  {}", path.display())
}

fn transcript_path_message(path: &std::path::Path) -> String {
    format!("Transcript file:\n\n  {}", path.display())
}

pub(super) fn handle_transcript_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/transcript" && trimmed != "/transcript path" {
        if trimmed.starts_with("/transcript ") {
            app.push_display_message(DisplayMessage::error(
                "Usage: /transcript or /transcript path".to_string(),
            ));
            return true;
        }
        return false;
    }

    let session_id = active_session_id(app);
    let path = match crate::session::session_path(&session_id) {
        Ok(path) => path,
        Err(error) => {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to resolve transcript path: {}",
                error
            )));
            return true;
        }
    };

    if !app.is_remote && app.session.id == session_id && app.session.save().is_err() {
        crate::logging::warn("Could not save session changes");
    }

    if trimmed == "/transcript path" {
        app.push_display_message(DisplayMessage::system(transcript_path_message(&path)));
        app.set_status_notice("Transcript path");
        return true;
    }

    match super::super::helpers::open_path_or_url_detached(&path) {
        Ok(()) => {
            app.push_display_message(DisplayMessage::system(transcript_opened_message(&path)));
            app.set_status_notice("Transcript opened");
        }
        Err(error) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to open transcript file {}: {}",
            path.display(),
            error
        ))),
    }

    true
}

pub(in crate::tui::app) fn handle_git_status_completed(
    app: &mut App,
    completed: GitStatusCompleted,
) {
    if completed.session_id != active_session_id(app) {
        return;
    }

    match completed.result {
        Ok(message) => {
            app.push_display_message(DisplayMessage::system(message));
            app.set_status_notice("Git status");
        }
        Err(error) => app.push_display_message(DisplayMessage::error(error)),
    }
}
