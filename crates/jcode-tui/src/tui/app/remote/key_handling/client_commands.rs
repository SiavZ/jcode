// Purpose: Handle help, checkpoint, reload, task, plugin and update commands for remote clients.
// Invariants: Retain explicit client and server reload semantics and report an invalid update channel before dispatch.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/input_help.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/rewind.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/update.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
use super::*;

pub(super) async fn handle(
    app: &mut App,
    remote: &mut RemoteConnection,
    trimmed: &str,
) -> Result<bool> {
    if let Some(topic) = trimmed
        .strip_prefix("/help ")
        .or_else(|| trimmed.strip_prefix("/? "))
    {
        if let Some(help) = app.command_help(topic) {
            app.push_display_message(DisplayMessage::system(help));
        } else {
            app.push_display_message(DisplayMessage::error(format!(
                "Unknown command '{}'. Use /help to list commands.",
                topic.trim()
            )));
        }
        return Ok(true);
    }

    if trimmed == "/help" || trimmed == "/?" || trimmed == "/commands" {
        app.help_scroll = Some(0);
        return Ok(true);
    }

    if app_mod::commands::handle_dictation_command(app, trimmed) {
        return Ok(true);
    }

    if handle_remote_rewind_command(app, remote, trimmed).await? {
        return Ok(true);
    }

    if trimmed == "/reload" {
        let client_needs_reload = app.has_newer_binary();
        let server_needs_reload = app.remote_server_has_update.unwrap_or(client_needs_reload);

        if !client_needs_reload && !server_needs_reload {
            app.push_display_message(DisplayMessage::system(
                "No newer binary found. Nothing to reload.".to_string(),
            ));
            return Ok(true);
        }

        if server_needs_reload {
            app.append_reload_message("Reloading server with newer binary...");
            remote.reload().await?;
        }

        if client_needs_reload {
            app.push_display_message(DisplayMessage::system(
                "Reloading client with newer binary...".to_string(),
            ));
            let session_id = app.reload_handoff_session_id();
            app.save_input_for_reload(&session_id);
            app.reload_requested = Some(session_id);
            app.should_quit = true;
        }
        return Ok(true);
    }

    if trimmed == "/client-reload" {
        app.push_display_message(DisplayMessage::system("Reloading client...".to_string()));
        let session_id = app.reload_handoff_session_id();
        app.save_input_for_reload(&session_id);
        app.reload_requested = Some(session_id);
        app.should_quit = true;
        return Ok(true);
    }

    if trimmed == "/server-reload" {
        app.append_reload_message("Reloading server...");
        remote.reload().await?;
        return Ok(true);
    }

    if trimmed == "/tasks" {
        app.open_tasks_dialog();
        return Ok(true);
    }

    if trimmed.split_whitespace().next() == Some("/plugin") {
        app_mod::state_ui::handle_info_command(app, trimmed);
        return Ok(true);
    }

    if trimmed == "/mcp" || trimmed.starts_with("/mcp ") {
        let args: Vec<String> = trimmed
            .split_whitespace()
            .skip(1)
            .map(str::to_string)
            .collect();
        if args.is_empty() {
            app.dialog = Some(crate::tui::dialog::Dialog::mcp_loading());
        }
        app_mod::dialog_actions::send_mcp_command(app, remote, args).await;
        return Ok(true);
    }

    if let Some(args) = app_mod::agent_profiles::agent_profile_args(trimmed) {
        app_mod::agent_profiles::send_agent_profile_command(app, remote, args).await;
        return Ok(true);
    }

    if trimmed == "/continue" || trimmed == "/resumeall" || trimmed == "/resume-all" {
        app.push_display_message(DisplayMessage::system(
            "Continuing all interrupted sessions...".to_string(),
        ));
        match remote.resume_all_sessions().await {
            Ok(_) => app.set_status_notice("Continuing interrupted sessions..."),
            Err(error) => {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to continue sessions: {}",
                    error
                )));
                app.set_status_notice("Continue all failed");
            }
        }
        return Ok(true);
    }

    if trimmed == "/rebuild" {
        let session_id = app
            .remote_session_id
            .clone()
            .unwrap_or_else(|| crate::id::new_id("ses"));
        app.start_background_client_rebuild(session_id);
        return Ok(true);
    }

    if let Some(parsed) = App::parse_update_command_channel(trimmed) {
        match parsed {
            Ok(explicit_channel) => {
                handle_remote_update_command(app, remote, explicit_channel).await?;
            }
            Err(usage) => {
                app.set_status_notice(usage);
            }
        }
        return Ok(true);
    }

    if trimmed == "/quit" {
        crate::telemetry::end_session_with_reason(
            app.provider.name(),
            &app.provider.model(),
            crate::telemetry::SessionEndReason::NormalExit,
        );
        // In remote mode the shared server owns session lifecycle persistence.
        // Exiting this client should not overwrite the server's session file.
        app.should_quit = true;
        return Ok(true);
    }

    Ok(false)
}
