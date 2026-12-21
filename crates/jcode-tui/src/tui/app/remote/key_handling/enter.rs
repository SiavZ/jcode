// Purpose: Route composer submissions, SSH commands and skill invocations in precedence order.
// Invariants: Guard pending restores and cloud handoffs before consuming attachments. Preserve ordinary file paths as prompts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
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
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/ssh_slash_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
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
            app.prepare_local_tools(remote).await?;
            return Ok(());
        }
        if app_mod::commands_dispatch::handle_ssh_presentation_command(app, trimmed) {
            if matches!(trimmed.split_whitespace().next(), Some("/todos" | "/todo")) {
                remote.request_todos().await?;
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
                input_dispatch::submit_remote_input_shell(
                    app,
                    remote,
                    prepared.raw_input,
                    "git status --short --branch".to_string(),
                )
                .await?;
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
/// Route a slash input through the remote client instead of the local
/// `submit_input` path. Built-in slash commands still belong to the client,
/// but a skill invocation with a trailing prompt must become a remote turn.
/// Calling `App::submit_input` directly for that case sets `pending_turn`,
/// which only the local run loop consumes, leaving remote sessions stuck in
/// the sending state.
pub(in crate::tui::app) async fn submit_remote_slash_input(
    app: &mut App,
    remote: &mut RemoteConnection,
    prepared: input::PreparedInput,
) -> Result<()> {
    let raw_input = prepared.routing_input().to_string();

    if !prepared.images.is_empty()
        && matches!(
            raw_input.split_whitespace().next(),
            Some("/plugin" | "/tasks" | "/mcp" | "/agents" | "/rewind" | "/subagent")
        )
    {
        restore_prepared_remote_input(app, prepared);
        app.set_status_notice("Send or stash attached images before opening this dialog");
        return Ok(());
    }
    if raw_input.split_whitespace().next() == Some("/agents") {
        app_mod::commands::handle_agents_command(app, raw_input.trim());
        return Ok(());
    }

    if let Some(args) = app_mod::agent_profiles::agent_profile_args(&raw_input) {
        app_mod::agent_profiles::send_agent_profile_command(app, remote, args).await;
        return Ok(());
    }

    if crate::tui::is_ssh_remote() {
        // Box the shared dispatcher because its non-SSH fallback can call
        // this entry point. The SSH branch terminates in a wire send instead.
        return Box::pin(submit_prepared_remote_enter_input(app, remote, prepared)).await;
    }

    // Text that merely starts with `/` is not necessarily a command. A terminal
    // file drop (`/tmp/shot.png`) or a bare path (`/home/me/notes`) is ordinary
    // user input. Routing those through `App::submit_input` stages a *local*
    // turn via `pending_turn`, which no remote run loop consumes, so the client
    // parks in "Sending" forever. Send them as a normal remote turn instead.
    //
    // `/?` is the one builtin whose token is not identifier-shaped, so it is
    // allowed through explicitly.
    // Resolve registered multi-word skill names before falling back to the
    // existing single-token command handling.
    let snapshot = app.current_skills_snapshot();
    let trimmed = raw_input.trim();
    let is_command_shaped = trimmed == "/?"
        || (input::parse_dropped_paths(&raw_input).is_none()
            && (snapshot.resolve_invocation(&raw_input).is_some()
                || app_mod::commands_dispatch::contains_registered_slash_command(trimmed)));
    if !is_command_shaped {
        return submit_prepared_remote_input(app, remote, prepared).await;
    }

    let Some(invocation) = snapshot.resolve_invocation(&raw_input) else {
        restore_prepared_remote_input(app, prepared);
        app.submit_input_with_routing(raw_input);
        return Ok(());
    };

    let Some(trailing_prompt) = invocation.prompt else {
        restore_prepared_remote_input(app, prepared);
        app.submit_input_with_routing(raw_input);
        return Ok(());
    };

    let skill_name = invocation.name.to_string();
    let mut skill = snapshot.get(&skill_name).cloned();
    if skill.is_none() {
        app.refresh_skills_snapshot();
        skill = app.current_skills_snapshot().get(&skill_name).cloned();
    }
    let turned_off = crate::skill_overrides::mode(&crate::skill_overrides::load(), &skill_name)
        == crate::skill_overrides::SkillMode::Off;
    if skill.is_none() || turned_off {
        // Preserve the existing unknown-skill and built-in slash-command
        // handling, including the helpful endorsed-skill installation hint
        // and the turned-off notice, without sending the trailing prompt.
        restore_prepared_remote_input(app, prepared);
        app.submit_input_with_routing(raw_input);
        return Ok(());
    }

    // Reuse the normal bare invocation path to update active_skill and show
    // the activation notice, then prepare only the trailing prompt for the
    // remote request. This avoids duplicating slash-command presentation and
    // keeps pasted images attached to the same user turn.
    app.input = format!("/{}", skill_name);
    app.cursor_pos = app.input.len();
    app.pending_images.clear();
    app.submit_input();

    let expanded_prompt = invocation
        .prompt_from_input(&prepared.expanded)
        .unwrap_or(trailing_prompt)
        .to_string();
    submit_prepared_remote_input(
        app,
        remote,
        input::PreparedInput {
            image_markers: prepared.image_markers,
            routing_input: Some(trailing_prompt.to_string()),
            pasted_contents: prepared.pasted_contents,
            raw_input: prepared.raw_input,
            expanded: expanded_prompt,
            images: prepared.images,
        },
    )
    .await
}
