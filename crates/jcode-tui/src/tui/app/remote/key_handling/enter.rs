// Purpose: Route composer submissions, SSH commands and skill invocations in precedence order.
// Invariants: Guard pending restores and cloud handoffs before consuming attachments. Preserve ordinary file paths as prompts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter/slash_input.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/planning_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/review_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/workflow_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling_runtime_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── crates/jcode-tui/src/tui/mod.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/ssh_slash_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter/slash_input.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/queued.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/prepared_command.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// └── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
use super::*;

mod slash_input;
pub(in crate::tui::app) use slash_input::submit_remote_slash_input;

/// Everything a plain Enter does with the composer contents in a remote
/// session: slash commands, shell commands, and prompts. Shared by the key
/// handler and by the turn-end dispatcher for commands queued with Ctrl+Enter.
pub(in crate::tui::app) async fn submit_remote_enter_input(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> Result<()> {
    // Account names and settings belong to the local credential manager, not
    // the model. Consume them before slash routing, preview activation or the
    // nonempty-input guard, so empty values and /cancel work here too.
    if let Some(pending) = app.pending_account_input.take() {
        let input = std::mem::take(&mut app.input);
        let value = app.expand_paste_placeholders(&input);
        app.cursor_pos = 0;
        app.pasted_contents.clear();
        app.clear_input_undo_history();
        app.handle_pending_account_input(pending, value);
        return Ok(());
    }
    if app.activate_picker_from_preview() {
        return Ok(());
    }
    if !app.input.is_empty() {
        let command = input::expand_paste_placeholders(app, &app.input)
            .trim()
            .to_string();
        if !app_mod::commands_cloud::check_cloud_handoff_input(app, &command) {
            return Ok(());
        }
        if app.cloud_handoff_blocks_work()
            && app_mod::commands_cloud::parse_cloud_command(app.input.trim()).is_none()
        {
            app.set_status_notice(
                "Cloud handoff pending. Use /cloud cancel before submitting more work.",
            );
            return Ok(());
        }
        let Some(prepared) = take_remote_draft(app, remote) else {
            return Ok(());
        };
        return submit_prepared_remote_enter_input(app, remote, prepared).await;
    }
    Ok(())
}

/// Already-expanded input shares Enter's wire-backed handlers without touching
/// the composer or consulting the laptop's skill catalog in SSH mode.
pub(in crate::tui::app) async fn submit_prepared_remote_enter_input(
    app: &mut App,
    remote: &mut RemoteConnection,
    prepared: input::PreparedInput,
) -> Result<()> {
    let mut action = None;
    dispatch_prepared(app, remote, prepared, &mut action).await?;
    if let Some(action) = action {
        app.note_client_action(action);
    }
    Ok(())
}

fn restore_failed_command(app: &mut App, prepared: input::PreparedInput, error: anyhow::Error) {
    let command = prepared
        .routing_input()
        .split_whitespace()
        .next()
        .unwrap_or("command")
        .to_string();
    app.push_display_message(DisplayMessage::error(format!(
        "Failed to send {command}: {error}"
    )));
    // Raw input with its paste slots, not the expanded loop prompt.
    restore_prepared_remote_input(app, prepared);
    app.set_status_notice("Command not sent. Draft restored.");
}

async fn dispatch_prepared(
    app: &mut App,
    remote: &mut RemoteConnection,
    prepared: input::PreparedInput,
    action: &mut Option<crate::serverless::gateway::client_view::Action>,
) -> Result<()> {
    if app.rewind_ui.restore_request.is_some()
        || (app.rewind_ui.replaced_session.is_some()
            && !matches!(
                prepared.routing_input().trim(),
                "/reload" | "/server-reload"
            ))
    {
        restore_prepared_remote_input(app, prepared);
        app.set_status_notice("Wait for the checkpoint restore result");
        return Ok(());
    }
    {
        if !prepared.images.is_empty()
            && matches!(
                app_mod::commands_cloud::parse_cloud_command(prepared.routing_input().trim()),
                Some(
                    app_mod::commands_cloud::CloudCommand::Move { .. }
                        | app_mod::commands_cloud::CloudCommand::MoveSelected { .. }
                        | app_mod::commands_cloud::CloudCommand::Return
                )
            )
        {
            // Alternate slash submissions already consumed the composer, so
            // the regular handoff guard cannot see these attachments anymore.
            restore_prepared_remote_input(app, prepared);
            app.push_display_message(DisplayMessage::error(
                "Cloud handoff not queued: attachments would be lost. Send or save them, then retry. Nothing was removed.",
            ));
            return Ok(());
        }
        if !app_mod::commands_cloud::check_cloud_handoff_input(app, prepared.routing_input().trim())
        {
            restore_prepared_remote_input(app, prepared);
            return Ok(());
        }
        if app.cloud_handoff_blocks_work()
            && app_mod::commands_cloud::parse_cloud_command(prepared.routing_input().trim())
                .is_none()
        {
            restore_prepared_remote_input(app, prepared);
            app.set_status_notice(
                "Cloud handoff pending. Use /cloud cancel before submitting more work.",
            );
            return Ok(());
        }
        let trimmed = prepared.routing_input().trim();
        if app.pending_login.is_none()
            && app.pending_account_input.is_none()
            && app.pending_ssh_remote_name.is_none()
        {
            *action = App::builtin_action(trimmed);
        }
        if !prepared.images.is_empty()
            && matches!(
                trimmed.split_whitespace().next(),
                Some("/plugin" | "/tasks" | "/mcp" | "/rewind" | "/subagent")
            )
        {
            restore_prepared_remote_input(app, prepared);
            app.set_status_notice("Send or stash attached images before using this command");
            return Ok(());
        }

        // Before the SSH gate: `/local` must work from a client attached
        // to the cloud copy, because the return is coordinated locally.
        if app_mod::commands_cloud::parse_cloud_command(trimmed).is_some() {
            let session_id = app_mod::commands::active_session_id(app);
            if crate::tui::is_ssh_remote()
                && matches!(
                    app_mod::commands_cloud::parse_cloud_command(trimmed),
                    Some(
                        app_mod::commands_cloud::CloudCommand::Move { .. }
                            | app_mod::commands_cloud::CloudCommand::MoveSelected { .. }
                    )
                )
            {
                app.push_display_message(DisplayMessage::error(
                            "This session already runs on a remote host. Use /local to bring it back first.".to_string(),
                        ));
                return Ok(());
            }
            if matches!(
                app_mod::commands_cloud::parse_cloud_command(trimmed),
                Some(
                    app_mod::commands_cloud::CloudCommand::Move { .. }
                        | app_mod::commands_cloud::CloudCommand::MoveSelected { .. }
                )
            ) {
                // A fresh session is not on disk until its first message, and
                // `jcode cloud move` loads it from disk. The daemon holds the
                // model, effort and account, so ask it to write the file now.
                if let Err(error) = remote.persist_session().await {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Could not save this session before moving it: {error}. Nothing moved."
                    )));
                    return Ok(());
                }
            }
            app_mod::commands_cloud::handle_cloud_command(app, trimmed, &session_id);
            return Ok(());
        }

        if trimmed.split_whitespace().next() == Some("/agents") {
            app_mod::commands::handle_agents_command(app, trimmed);
            return Ok(());
        }
        if app_mod::auth::handle_ssh_usage_command_remote(app, trimmed, remote).await? {
            return Ok(());
        }
        if ssh_sessions::handle_command(app, remote, trimmed).await? {
            return Ok(());
        }
        if let Some((command, args)) = ssh_runtime_command(trimmed)
            && (crate::tui::is_ssh_remote() || command == "poke")
        {
            if let Err(error) = remote.runtime_command(command, args).await {
                restore_failed_command(app, prepared, error);
                *action = None;
                return Ok(());
            }
            app.set_status_notice(format!("Requested remote {command}"));
            return Ok(());
        }

        if crate::tui::is_ssh_remote() && trimmed == "/client-reload" {
            let Some(session_id) = app
                .remote_session_id
                .clone()
                .or_else(|| app.resume_session_id.clone())
            else {
                app.push_display_message(DisplayMessage::system(
                    "Wait for the remote session to connect before reloading the client."
                        .to_string(),
                ));
                return Ok(());
            };
            app.save_input_for_reload(&session_id);
            app.reload_requested = Some(session_id);
            app.should_quit = true;
            return Ok(());
        }
        // Jarvis belongs to this terminal, even when the agent runs elsewhere.
        if app.handle_jarvis_command(trimmed, Some(remote.jarvis_tools_configured)) {
            // The tick loop registers the tools again after a reconnect.
            if let Err(error) = app.prepare_local_tools(remote).await {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to update the voice setup: {error}"
                )));
            }
            return Ok(());
        }
        if app_mod::commands_dispatch::handle_ssh_presentation_command(app, trimmed) {
            if matches!(trimmed.split_whitespace().next(), Some("/todos" | "/todo"))
                && let Err(error) = remote.request_todos().await
            {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to refresh todos: {error}"
                )));
            }
            return Ok(());
        }

        if app_mod::commands_dispatch::handle_ssh_unsupported_command(app, trimmed) {
            return Ok(());
        }

        if crate::tui::is_ssh_remote() && trimmed.starts_with('/') {
            let token = trimmed.split_whitespace().next();
            if !app_mod::registered_command_names().any(|name| Some(name) == token) {
                // Local prefix parsers are not a remote skill resolver. In
                // particular /plan-custom and /improve-custom must not become
                // client-side loop commands or consult laptop session storage.
                return submit_prepared_remote_input(app, remote, prepared).await;
            }
        }

        if crate::tui::is_ssh_remote() && trimmed.split_whitespace().next() == Some("/git") {
            if matches!(trimmed, "/git" | "/git status") {
                // The daemon resolves its own CWD. Never consult local git or
                // interpolate the remote working directory into a shell string.
                let command = "git status --short --branch".to_string();
                if !input_dispatch::submit_prepared_remote_shell(app, remote, prepared, command)
                    .await
                {
                    *action = None;
                }
            } else {
                app.push_display_message(DisplayMessage::error("Usage: /git or /git status"));
            }
            return Ok(());
        }

        if client_commands::handle(app, remote, trimmed).await? {
            return Ok(());
        }
        if model_commands::handle(app, remote, trimmed).await? {
            return Ok(());
        }
        if review_commands::handle(app, remote, trimmed).await? {
            return Ok(());
        }
        if session_commands::handle(app, remote, trimmed, &prepared.images).await? {
            return Ok(());
        }
        if workflow_commands::handle(app, remote, trimmed).await? {
            return Ok(());
        }
        if planning_commands::handle(app, remote, trimmed).await? {
            return Ok(());
        }
        match loop_commands::handle_loop_command(app, remote, trimmed).await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => {
                restore_failed_command(app, prepared, error);
                *action = None;
                return Ok(());
            }
        }
        if trimmed.starts_with('/') {
            if crate::tui::is_ssh_remote() {
                // Known client commands must never fall through as an agent
                // prompt. Unknown skills and absolute paths belong to the VM.
                let token = trimmed.split_whitespace().next();
                if (app_mod::registered_command_names().any(|name| Some(name) == token)
                    || app_mod::commands_dispatch::ssh_presentation_command(trimmed))
                    && app_mod::commands_dispatch::dispatch_local_command(app, trimmed)
                {
                    return Ok(());
                }
                return submit_prepared_remote_input(app, remote, prepared).await;
            }
            // Skills and paths are not actions. The local fallback logs only
            // the built-ins it actually claims, including command sequences.
            *action = None;
            submit_remote_slash_input(app, remote, prepared).await?;
            return Ok(());
        }

        if app.route_next_prompt_to_new_session {
            route_prepared_input_to_new_remote_session(app, remote, prepared).await?;
            return Ok(());
        }

        match app.send_action(false) {
            SendAction::Submit => submit_prepared_remote_input(app, remote, prepared).await?,
            SendAction::Queue => {
                queue_prepared_remote_input(app, prepared);
            }
            SendAction::Interleave => {
                app.send_interleave_now(prepared.expanded, prepared.images, remote)
                    .await;
            }
        }
    }
    Ok(())
}
