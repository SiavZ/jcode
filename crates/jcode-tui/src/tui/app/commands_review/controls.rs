// Purpose: Handle /observe, /review, /autoreview, /judge and /autojudge commands and reset the current session with its side panel.
// Invariants: Autoreview and autojudge never launch for remote or replay sessions, and only a full session reset clears the global active diagram registry.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/prompts.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// └── crates/jcode-tui/src/tui/mermaid.rs
use super::*;

/// Drop every side panel page belonging to the discarded session (#605).
///
/// The server only emits `SidePanelState` when a page is written, so nothing
/// else ever tells the client to drop the old session's pages. Shared by both
/// `/clear` implementations so they cannot drift apart again.
pub(crate) fn clear_side_panel_for_new_session(app: &mut App) {
    app.close_panel_image_preview();
    app.apply_side_panel_snapshot(crate::side_panel::SidePanelSnapshot::default());
    app.last_side_panel_focus_id = None;
    app.diff_pane_scroll = 0;
    app.diff_pane_scroll_x = 0;
}

pub(in crate::tui::app) fn reset_current_session(app: &mut App) {
    app.session.mark_closed();
    if app.session.save().is_err() {
        crate::logging::warn("Could not save session changes");
    }
    app.clear_provider_messages();
    app.clear_display_messages();
    // A streaming mermaid preview (STREAMING_PREVIEW_DIAGRAM) belongs to the
    // transcript being discarded; clear it with the rest of the streaming
    // render state so it cannot outlive the reset (remote /clear at
    // remote/key_handling.rs does the same).
    app.clear_streaming_render_state();
    app.reset_session_usage();
    // The WHOLE transcript is discarded, so every entry in the process-global
    // ACTIVE_DIAGRAMS registry is now orphaned; drop them so the pinned pane
    // and the Margin info widget (which draws get_active_diagrams()[0])
    // cannot keep showing a diagram from the old transcript. Only
    // full-discard paths may do this: partial-retention paths (/rewind,
    // Ctrl+R recovery) deliberately keep the registry because body-cache
    // prefix reuse means retained messages do not re-render/re-register
    // (see the comments at the /rewind handlers in commands.rs).
    crate::tui::mermaid::clear_active_diagrams();
    app.swarm_plan_items.clear();
    app.swarm_plan_version = None;
    app.swarm_plan_swarm_id = None;
    app.queued_messages.clear();
    app.queued_message_images.clear();
    app.queued_commands.clear();
    app.queued_command_attachments.clear();
    app.pasted_contents.clear();
    app.pending_images.clear();
    app.clear_inline_image_state();
    app.active_skill = None;
    app.improve_mode = None;
    let mut session = Session::create(None, None);
    session.mark_active();
    session.model = Some(app.provider.model());
    session.provider_key = crate::session::derive_session_provider_key(app.provider.name());
    session.autoreview_enabled = Some(app.autoreview_enabled);
    session.autojudge_enabled = Some(app.autojudge_enabled);
    session.ensure_initial_session_context_message();
    app.invalidate_rewind_ui();
    app.activate_prompt_history(&session.id);
    app.session = session;
    app.adopt_prompt_history_display();
    clear_side_panel_for_new_session(app);
    app.provider_session_id = None;
}

fn observe_status_message(app: &App) -> String {
    format!(
        "Observe mode: {}\n\nWhen enabled, the side panel shows a transient Observe page with only the latest useful tool call or tool result added to context. UI/bookkeeping tools like side_panel, goal, and todo reads/writes are skipped so the view stays readable. It is not persisted to disk.",
        if app.observe_mode_enabled() {
            "enabled"
        } else {
            "disabled"
        }
    )
}

pub(in crate::tui::app) fn handle_observe_command(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/observe") {
        return false;
    }

    let arg = trimmed.strip_prefix("/observe").unwrap_or("").trim();
    match arg {
        "" => {
            let enabled = !app.observe_mode_enabled();
            app.set_observe_mode_enabled(enabled, true);
            if enabled {
                app.set_status_notice("Observe: ON");
                app.push_display_message(DisplayMessage::system(
                    "Observe mode enabled - the side panel now tracks the latest useful tool call/result added to context."
                        .to_string(),
                ));
            } else {
                app.set_status_notice("Observe: OFF");
                app.push_display_message(DisplayMessage::system(
                    "Observe mode disabled.".to_string(),
                ));
            }
        }
        "on" => {
            app.set_observe_mode_enabled(true, true);
            app.set_status_notice("Observe: ON");
            app.push_display_message(DisplayMessage::system(
                "Observe mode enabled - the side panel now tracks the latest useful tool call/result added to context."
                    .to_string(),
            ));
        }
        "off" => {
            app.set_observe_mode_enabled(false, false);
            app.set_status_notice("Observe: OFF");
            app.push_display_message(DisplayMessage::system("Observe mode disabled.".to_string()));
        }
        "status" => {
            app.push_display_message(DisplayMessage::system(observe_status_message(app)));
        }
        _ => {
            app.push_display_message(DisplayMessage::error(
                "Usage: /observe [on|off|status]".to_string(),
            ));
        }
    }

    true
}

pub(in crate::tui::app) fn maybe_trigger_autoreview_local(app: &mut App) {
    if !app.autoreview_enabled || app.is_remote || app.is_replay {
        return;
    }
    if let Err(error) = launch_autoreview_window_local(app) {
        app.push_display_message(DisplayMessage::error(format!(
            "Failed to launch autoreview: {}",
            error
        )));
        app.set_status_notice("Autoreview launch failed");
    }
}

pub(in crate::tui::app) fn maybe_trigger_autojudge_local(app: &mut App) {
    if !app.autojudge_enabled || app.is_remote || app.is_replay {
        return;
    }
    if let Err(error) = launch_autojudge_window_local(app) {
        app.push_display_message(DisplayMessage::error(format!(
            "Failed to launch autojudge: {}",
            error
        )));
        app.set_status_notice("Autojudge launch failed");
    }
}

pub(in crate::tui::app) fn handle_review_command_local(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/review") {
        return false;
    }

    let rest = trimmed.strip_prefix("/review").unwrap_or("").trim();

    if rest.is_empty() {
        if let Err(error) = launch_review_once_local(app) {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to launch review: {}",
                error
            )));
            app.set_status_notice("Review launch failed");
        }
        return true;
    }

    app.push_display_message(DisplayMessage::error("Usage: /review".to_string()));
    true
}

pub(in crate::tui::app) fn handle_autoreview_command_local(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/autoreview") {
        return false;
    }

    let rest = trimmed.strip_prefix("/autoreview").unwrap_or("").trim();

    if rest.is_empty() || matches!(rest, "status" | "show") {
        app.push_display_message(DisplayMessage::system(autoreview_status_message(app)));
        return true;
    }

    match rest {
        "on" => {
            app.set_autoreview_feature_enabled(true);
            if app.session.save().is_err() {
                crate::logging::warn("Could not save session changes");
            }
            app.push_display_message(DisplayMessage::system(
                "Autoreview enabled for this session.".to_string(),
            ));
            app.set_status_notice("Autoreview: ON");
            true
        }
        "off" => {
            app.set_autoreview_feature_enabled(false);
            if app.session.save().is_err() {
                crate::logging::warn("Could not save session changes");
            }
            app.push_display_message(DisplayMessage::system(
                "Autoreview disabled for this session.".to_string(),
            ));
            app.set_status_notice("Autoreview: OFF");
            true
        }
        "now" => {
            if let Err(error) = launch_autoreview_window_local(app) {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to launch autoreview: {}",
                    error
                )));
                app.set_status_notice("Autoreview launch failed");
            }
            true
        }
        _ => {
            app.push_display_message(DisplayMessage::error(
                "Usage: /autoreview [on|off|status|now]".to_string(),
            ));
            true
        }
    }
}

pub(in crate::tui::app) fn handle_judge_command_local(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/judge") {
        return false;
    }

    let rest = trimmed.strip_prefix("/judge").unwrap_or("").trim();

    if rest.is_empty() {
        if let Err(error) = launch_judge_once_local(app) {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to launch judge: {}",
                error
            )));
            app.set_status_notice("Judge launch failed");
        }
        return true;
    }

    app.push_display_message(DisplayMessage::error("Usage: /judge".to_string()));
    true
}

pub(in crate::tui::app) fn handle_autojudge_command_local(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/autojudge") {
        return false;
    }

    let rest = trimmed.strip_prefix("/autojudge").unwrap_or("").trim();

    if rest.is_empty() || matches!(rest, "status" | "show") {
        app.push_display_message(DisplayMessage::system(autojudge_status_message(app)));
        return true;
    }

    match rest {
        "on" => {
            app.set_autojudge_feature_enabled(true);
            if app.session.save().is_err() {
                crate::logging::warn("Could not save session changes");
            }
            app.push_display_message(DisplayMessage::system(
                "Autojudge enabled for this session.".to_string(),
            ));
            app.set_status_notice("Autojudge: ON");
            true
        }
        "off" => {
            app.set_autojudge_feature_enabled(false);
            if app.session.save().is_err() {
                crate::logging::warn("Could not save session changes");
            }
            app.push_display_message(DisplayMessage::system(
                "Autojudge disabled for this session.".to_string(),
            ));
            app.set_status_notice("Autojudge: OFF");
            true
        }
        "now" => {
            if let Err(error) = launch_autojudge_window_local(app) {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to launch autojudge: {}",
                    error
                )));
                app.set_status_notice("Autojudge launch failed");
            }
            true
        }
        _ => {
            app.push_display_message(DisplayMessage::error(
                "Usage: /autojudge [on|off|status|now]".to_string(),
            ));
            true
        }
    }
}
