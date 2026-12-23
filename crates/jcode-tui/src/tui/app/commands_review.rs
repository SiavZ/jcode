// Purpose: Clone sessions, resolve feedback parents and start local or remote review windows.
// Invariants: Bound parent traversal and defer remote role selection to the daemon.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/prompts.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/transcript.rs
// ├── crates/jcode-tui/src/tui/app/commands_review_clone_tests.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_605_clear_side_panel.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve/prompts.rs
// ├── crates/jcode-tui/src/tui/app/commands_manual_subagent.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-tui/src/tui/app/commands_review_clone_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_605_clear_side_panel.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/panel_image_preview.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
//! Local feedback commands, fork persistence and terminal launch adapters.
//!
//! Inbound tree: commands dispatch -> launch_forked_session_local -> clone_session_for_prompt.
//! Outbound tree: shared Session clone policy -> save -> startup submission -> terminal spawn.
//! Review/judge transcript filtering and reset helpers retain their separate policies.
use super::commands::{REVIEW_PREFERRED_MODEL, active_session_id, active_working_dir};
use super::{App, DisplayMessage};
use crate::id;
use crate::message::{ContentBlock, Role, ToolCall};
use crate::session::{Session, StoredMessage};
use std::time::Instant;
mod transcript;
use transcript::apply_judge_visible_context_if_needed;
mod prompts;
pub(super) use prompts::*;
mod controls;
pub(super) use controls::*;
fn is_analysis_feedback_session_title(title: Option<&str>) -> bool {
    matches!(title, Some("review" | "autoreview" | "judge" | "autojudge"))
}

fn resolve_feedback_target_session_id(session_id: &str) -> String {
    let mut current_id = session_id.to_string();

    for _ in 0..16 {
        let Ok(session) = Session::load(&current_id) else {
            break;
        };

        if !is_analysis_feedback_session_title(session.title.as_deref()) {
            return current_id;
        }

        let Some(parent_id) = session.parent_id.clone() else {
            return current_id;
        };

        if parent_id == current_id {
            return current_id;
        }

        current_id = parent_id;
    }

    current_id
}

pub(super) fn current_feedback_target_session_id(app: &App) -> String {
    resolve_feedback_target_session_id(&active_session_id(app))
}

pub(super) fn preferred_one_shot_review_override() -> Option<(String, String)> {
    let creds = crate::auth::codex::load_credentials().ok()?;
    let has_oauth = !creds.refresh_token.trim().is_empty() || creds.id_token.is_some();
    if has_oauth {
        Some((REVIEW_PREFERRED_MODEL.to_string(), "openai".to_string()))
    } else {
        None
    }
}

/// Any explicit choice, session or saved global (including "inherit"), wins
/// over the built-in preferred reviewer. Only an unconfigured role uses it.
fn feedback_model_override(
    app: &App,
    role: &str,
    configured: Option<String>,
) -> (Option<String>, Option<String>) {
    if let Some(choice) = app.session.effective_agent_model(role, configured) {
        return ((choice != "inherit").then_some(choice), None);
    }
    preferred_one_shot_review_override()
        .map(|(model, provider_key)| (Some(model), Some(provider_key)))
        .unwrap_or((None, None))
}

pub(super) fn current_review_model_override(app: &App) -> (Option<String>, Option<String>) {
    feedback_model_override(
        app,
        "review",
        crate::config::Config::load().autoreview.model,
    )
}

pub(super) fn current_judge_model_override(app: &App) -> (Option<String>, Option<String>) {
    feedback_model_override(app, "judge", crate::config::Config::load().autojudge.model)
}

fn clone_session_for_review(
    app: &App,
    session_title: &str,
    initial_model: String,
    provider_key_override: Option<String>,
) -> anyhow::Result<(String, String)> {
    let parent_session_id = current_feedback_target_session_id(app);
    let mut child = Session::create(Some(parent_session_id), Some(session_title.to_string()));
    child.inherit_history(&app.session);
    child.agent_profile = app.session.agent_profile.clone();
    child.working_dir = app.session.working_dir.clone();
    child.model = Some(initial_model);
    child.provider_key = provider_key_override.or_else(|| app.session.provider_key.clone());
    child.subagent_model = app.session.subagent_model.clone();
    child.autoreview_enabled = Some(false);
    child.autojudge_enabled = Some(false);
    child.status = crate::session::SessionStatus::Closed;
    child.save()?;
    Ok((child.id.clone(), child.display_name().to_string()))
}

#[cfg(test)]
#[path = "commands_review_clone_tests.rs"]
mod clone_tests;

pub(super) fn clone_session_for_prompt(app: &App) -> anyhow::Result<(String, String)> {
    // Purpose: persist the exact local fork before terminal/startup submission.
    // Inbound: launch_forked_session_local -> clone_session_for_prompt.
    // Outbound: Session::clone_for_fork -> save. Shared policy owns inheritance
    // and fresh runtime boundaries for this and the daemon snapshot consumer.
    let mut child = app.session.clone_for_fork();
    // Local effort changes are held by the provider before session persistence.
    child.reasoning_effort = app.provider.reasoning_effort();
    child.autoreview_enabled = Some(app.autoreview_enabled);
    child.autojudge_enabled = Some(app.autojudge_enabled);
    child.save()?;
    // Every user fork carries an independent copy of the parent's plan and todos.
    crate::todo::copy_fork_todo_state(&app.session.id, &child.id)?;
    Ok((child.id.clone(), child.display_name().to_string()))
}

pub(super) fn prepare_review_spawned_session(
    session_id: &str,
    startup_message: String,
    model_override: Option<String>,
    provider_key_override: Option<String>,
    title_override: Option<String>,
    parent_session_id_override: Option<String>,
) {
    if let Ok(mut session) = crate::session::Session::load(session_id) {
        session.autoreview_enabled = Some(false);
        session.autojudge_enabled = Some(false);
        if let Some(parent_session_id) = parent_session_id_override {
            session.parent_id = Some(parent_session_id);
        }
        if let Some(title) = title_override.clone() {
            session.title = Some(title);
        }
        if let Some(model) = model_override {
            session.model = Some(model);
        }
        if provider_key_override.is_some() {
            session.provider_key = provider_key_override;
        }
        apply_judge_visible_context_if_needed(&mut session, title_override.as_deref());
        let _ = session.save();
    }
    App::save_startup_message_for_session(session_id, startup_message);
}

pub(super) fn launch_prompt_in_new_session_local(
    app: &mut App,
    content: String,
    images: Vec<(String, String)>,
) -> anyhow::Result<bool> {
    launch_forked_session_local(app, Some((content, images)))
}

/// Fork (split) the current session into a new window. When `prompt` is
/// provided it is staged as the first submission of the forked session;
/// otherwise the fork opens idle with the cloned conversation.
pub(super) fn launch_forked_session_local(
    app: &mut App,
    prompt: Option<(String, Vec<(String, String)>)>,
) -> anyhow::Result<bool> {
    let (session_id, session_name) = clone_session_for_prompt(app)?;
    let has_prompt = prompt.is_some();
    if let Some((content, images)) = prompt {
        App::save_startup_submission_for_session(&session_id, content, images);
    }
    let exe = super::launch_client_executable();
    let cwd = active_working_dir(app)
        .filter(|path| path.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let socket = jcode_env::var("JCODE_SOCKET").ok();
    let opened = super::spawn_in_new_terminal(&exe, &session_id, &cwd, socket.as_deref())?;
    match (opened, has_prompt) {
        (true, true) => {
            app.push_display_message(DisplayMessage::system(format!(
                "↗ Next prompt launched in {}.",
                session_name
            )));
            app.set_status_notice("Prompt launched in new session");
        }
        (true, false) => {
            app.push_display_message(DisplayMessage::system(format!(
                "✂ Fork → {} (opened in new pane/window)",
                session_name
            )));
            app.set_status_notice(format!("Fork → {}", session_name));
        }
        (false, true) => {
            app.push_display_message(DisplayMessage::system(format!(
                "↗ New session {} created for the next prompt.\n\nNo terminal was opened automatically. Resume manually:\n\n  jcode --resume {}",
                session_name, session_id
            )));
            app.set_status_notice("Prompt session created");
        }
        (false, false) => {
            app.push_display_message(DisplayMessage::system(format!(
                "✂ Fork → {}\n\nNo terminal was opened automatically. Resume manually:\n\n  jcode --resume {}",
                session_name, session_id
            )));
            app.set_status_notice("Forked session created");
        }
    }
    Ok(opened)
}

fn launch_review_window_local(
    app: &mut App,
    session_title: &str,
    label: &str,
    startup_message: String,
    model_override: Option<String>,
    provider_key_override: Option<String>,
) -> anyhow::Result<bool> {
    let initial_model = model_override
        .clone()
        .unwrap_or_else(|| current_autoreview_model_summary(app));
    let (session_id, session_name) = clone_session_for_review(
        app,
        session_title,
        initial_model,
        provider_key_override.clone(),
    )?;
    prepare_review_spawned_session(
        &session_id,
        startup_message,
        model_override,
        provider_key_override,
        Some(session_title.to_string()),
        None,
    );
    let exe = super::launch_client_executable();
    let cwd = active_working_dir(app)
        .filter(|path| path.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let socket = jcode_env::var("JCODE_SOCKET").ok();
    let opened = super::spawn_in_new_terminal(&exe, &session_id, &cwd, socket.as_deref())?;
    if opened {
        app.push_display_message(DisplayMessage::system(format!(
            "🔍 {} launched in {}.",
            label, session_name
        )));
        app.set_status_notice(format!("{} launched", label));
    } else {
        app.push_display_message(DisplayMessage::system(format!(
            "🔍 {} session {} created.\n\nNo terminal was opened automatically. Resume manually:\n\n  jcode --resume {}",
            label, session_name, session_id
        )));
        app.set_status_notice(format!("{} session created", label));
    }
    Ok(opened)
}

fn launch_autoreview_window_local(app: &mut App) -> anyhow::Result<bool> {
    let parent_session_id = current_feedback_target_session_id(app);
    launch_review_window_local(
        app,
        "autoreview",
        "Autoreview",
        build_autoreview_startup_message(&parent_session_id),
        current_autoreview_model_override(app),
        None,
    )
}

fn launch_review_once_local(app: &mut App) -> anyhow::Result<bool> {
    let (model_override, provider_key_override) = current_review_model_override(app);
    let parent_session_id = current_feedback_target_session_id(app);
    launch_review_window_local(
        app,
        "review",
        "Review",
        build_review_startup_message(&parent_session_id),
        model_override,
        provider_key_override,
    )
}

fn launch_autojudge_window_local(app: &mut App) -> anyhow::Result<bool> {
    let parent_session_id = current_feedback_target_session_id(app);
    launch_review_window_local(
        app,
        "autojudge",
        "Autojudge",
        build_autojudge_startup_message(&parent_session_id),
        current_autojudge_model_override(app),
        None,
    )
}

fn launch_judge_once_local(app: &mut App) -> anyhow::Result<bool> {
    let (model_override, provider_key_override) = current_judge_model_override(app);
    let parent_session_id = current_feedback_target_session_id(app);
    launch_review_window_local(
        app,
        "judge",
        "Judge",
        build_judge_startup_message(&parent_session_id),
        model_override,
        provider_key_override,
    )
}

pub(super) fn queue_review_spawn_remote(
    app: &mut App,
    label: &str,
    parent_session_id: String,
    startup_message: String,
    model_override: Option<String>,
    provider_key_override: Option<String>,
) {
    app.pending_split_parent_session_id = Some(parent_session_id);
    app.pending_split_startup_message = Some(startup_message);
    // The server resolves feedback roles from its own defaults and credentials.
    // Do not overwrite its selection with this host's config after the split.
    app.pending_split_model_override = if app.is_remote { None } else { model_override };
    app.pending_split_provider_key_override = if app.is_remote {
        None
    } else {
        provider_key_override
    };
    app.pending_split_label = Some(label.to_string());
    app.pending_split_started_at = Some(Instant::now());
    app.pending_split_request = true;
    app.set_status_notice(format!("{} queued", label));
}

#[cfg(test)]
pub(super) fn queue_autojudge_remote(app: &mut App) {
    if !app.autojudge_enabled
        || app.pending_split_request
        || app.pending_split_startup_message.is_some()
    {
        return;
    }
    let parent_session_id = current_feedback_target_session_id(app);
    queue_review_spawn_remote(
        app,
        "Autojudge",
        parent_session_id.clone(),
        build_autojudge_startup_message(&parent_session_id),
        current_autojudge_model_override(app),
        None,
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ManualSubagentSpec {
    pub(super) subagent_type: String,
    pub(super) model: Option<String>,
    pub(super) session_id: Option<String>,
    pub(super) prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ImproveCommand {
    Run {
        plan_only: bool,
        focus: Option<String>,
    },
    Resume,
    Status,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RefactorCommand {
    Run {
        plan_only: bool,
        focus: Option<String>,
    },
    Resume,
    Status,
    Stop,
}

#[cfg(test)]
#[path = "tests/issue_605_clear_side_panel.rs"]
mod issue_605_clear_side_panel_tests;
