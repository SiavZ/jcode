// Purpose: Route slash input to a client command, a skill turn or an ordinary remote prompt.
// Invariants: File paths stay prompts. A skill prompt keeps its images and becomes a remote turn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/enter/slash_input.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── crates/jcode-tui/src/tui/mod.rs
use super::*;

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
