// Purpose: Handle login, dialog, picker, copy and selection keys before global shortcuts.
// Invariants: A consumed modal action must never also submit or edit the underlying draft.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles/sources.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/keys.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/accounts.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/update_rehearsal.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
use super::*;

pub(super) async fn handle(
    app: &mut App,
    code: KeyCode,
    modifiers: KeyModifiers,
    remote: &mut RemoteConnection,
    text_input: Option<&str>,
) -> Result<bool> {
    if app.handle_key_during_provider_failover(code) {
        return Ok(true);
    }

    if app.handle_ssh_login_key(code, modifiers, text_input) {
        return Ok(true);
    }
    // A local login picker preview must not capture native SSH /login.
    if code == KeyCode::Enter && crate::tui::is_ssh_remote() {
        let input = app.input.clone();
        if app.handle_ssh_login_command(input.trim()) {
            app.input.clear();
            app.cursor_pos = 0;
            return Ok(true);
        }
    }

    // Alt+5 always resets the simulator before modal routing, including in the
    // remote/client mode used by self-dev sessions.
    if app.handle_onboarding_sim_reset_shortcut(code, modifiers) {
        return Ok(true);
    }
    if app.handle_update_sim_shortcut(code, modifiers) {
        return Ok(true);
    }
    if app.handle_update_rehearsal_shortcut(code, modifiers) {
        return Ok(true);
    }

    // Cmd+5 toggles the onboarding rehearsal. Every other key goes to the real
    // onboarding handlers, exactly as on a first run.
    if app.handle_onboarding_sim_toggle_shortcut(code, modifiers) {
        return Ok(true);
    }

    if app.handle_onboarding_continue_prompt_key(code) {
        return Ok(true);
    }

    if app.prompt_history_search.is_some() {
        app.handle_prompt_history_search_key(code, modifiers);
        return Ok(true);
    }

    if app.dialog.is_some() {
        match app.handle_dialog_key(code, modifiers) {
            Some(crate::tui::dialog::DialogKey::Mcp(args)) => {
                app_mod::dialog_actions::send_mcp_command(app, remote, args).await;
            }
            Some(crate::tui::dialog::DialogKey::Rewind {
                checkpoint_id,
                mode,
            }) => {
                app_mod::rewind::restore_remote(app, remote, checkpoint_id, mode).await;
            }
            Some(crate::tui::dialog::DialogKey::AskUser {
                request_id,
                answers,
            }) => {
                if let Err(error) = remote.send_ask_user_response(request_id, answers).await {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to send your answers: {error}"
                    )));
                }
            }
            Some(crate::tui::dialog::DialogKey::StopTask(target)) => {
                app_mod::tasks_dialog_stop::stop_task_remote(app, remote, target).await;
            }
            _ => {}
        }
        return Ok(true);
    }

    if input::handle_scroll_overlay_key(app, code)? {
        return Ok(true);
    }

    if app.session_picker_overlay.is_some() {
        return app
            .handle_session_picker_key(code, modifiers)
            .map(|()| true);
    }

    if app.login_picker_overlay.is_some() {
        return app.handle_login_picker_key(code, modifiers).map(|()| true);
    }

    if app.account_picker_overlay.is_some() {
        if let Some(command) = app.next_account_picker_action(code, modifiers)? {
            app.handle_account_picker_command_remote(remote, command)
                .await?;
        }
        return Ok(true);
    }

    // Copy-selection mode owns the keyboard, mirroring the local path in
    // `input::handle_modal_key`. Without this, Enter/Y fell through to the
    // composer in client mode: Enter submitted the draft and letters were
    // typed into it, so nothing was ever copied.
    if app.copy_selection_mode {
        let ctrl_copy_or_quit = modifiers.contains(KeyModifiers::CONTROL)
            && matches!(code, KeyCode::Char('c') | KeyCode::Char('d'));
        if !ctrl_copy_or_quit {
            let _ = app.handle_copy_selection_key(code, modifiers)
                || input::handle_navigation_shortcuts(app, code, modifiers);
            return Ok(true);
        }
        if code == KeyCode::Char('c')
            && app
                .current_copy_selection_text()
                .is_some_and(|text| !text.is_empty())
        {
            app.copy_current_selection_to_clipboard();
            return Ok(true);
        }
    }

    if app.showing_agent_profile_sources() {
        return app
            .handle_agent_profile_sources_key(code, modifiers, remote)
            .await
            .map(|()| true);
    }

    if let Some(ref picker) = app.inline_interactive_state
        && !picker.preview
    {
        if code == KeyCode::Enter {
            if app.agent_profile_picker_request_id.is_some() && app.showing_agent_profiles() {
                return Ok(true);
            }
            let action = picker
                .filtered
                .get(picker.selected)
                .and_then(|index| picker.entries.get(*index))
                .filter(|entry| entry.active_option().is_some_and(|option| option.available))
                .map(|entry| entry.action.clone());
            match action {
                Some(crate::tui::PickerAction::AgentProfiles) => {
                    app_mod::agent_profiles::open_agent_profiles(app, remote).await;
                    return Ok(true);
                }
                Some(crate::tui::PickerAction::AgentProfileChoice(name)) => {
                    app.agent_profile_picker_request_id = None;
                    if let Some(name) = name {
                        app.open_agent_profile_sources(name);
                        return Ok(true);
                    }
                    app.inline_interactive_state = None;
                    app_mod::agent_profiles::send_agent_profile_command(
                        app,
                        remote,
                        vec!["off".into()],
                    )
                    .await;
                    return Ok(true);
                }
                _ => {}
            }
            let subagent_model = picker
                .filtered
                .get(picker.selected)
                .and_then(|index| picker.entries.get(*index))
                .and_then(|entry| match entry.action {
                    crate::tui::PickerAction::SubagentModelChoice { inherit: true } => Some(None),
                    crate::tui::PickerAction::SubagentModelChoice { inherit: false } => Some(Some(
                        crate::tui::app::inline_interactive::subagent_picker_model_spec(entry),
                    )),
                    _ => None,
                });
            if let Some(model) = subagent_model {
                remote.set_subagent_model(model).await?;
            }
            if let Some((target, model)) = picker
                .filtered
                .get(picker.selected)
                .and_then(|index| picker.entries.get(*index))
                .and_then(|entry| match entry.action {
                    crate::tui::PickerAction::AgentModelChoice {
                        target,
                        clear_override,
                    } => Some((
                        match target {
                            crate::tui::AgentModelTarget::Swarm => "swarm",
                            crate::tui::AgentModelTarget::Review => "review",
                            crate::tui::AgentModelTarget::Judge => "judge",
                            crate::tui::AgentModelTarget::Memory => "memory",
                            crate::tui::AgentModelTarget::Ambient => "ambient",
                        }
                        .to_string(),
                        (!clear_override).then(|| {
                            crate::tui::app::inline_interactive::subagent_picker_model_spec(entry)
                        }),
                    )),
                    _ => None,
                })
            {
                let global = app.agent_models_global_scope;
                app.pending_agent_model_request_id =
                    Some(remote.set_agent_model(target, model, global).await?);
            }
        }
        let result = app.handle_inline_interactive_key(code, modifiers);
        if !app.showing_agent_profiles() {
            app.agent_profile_picker_request_id = None;
        }
        return result.map(|()| true);
    }

    if app.handle_inline_interactive_preview_key(&code, modifiers)? {
        return Ok(true);
    }

    // While the runtime model picker preview is visible, route its
    // favorite/default hotkeys (Ctrl+O set default, Ctrl+N toggle favorite) to
    // the focused picker handler before the remote global Ctrl-key handling
    // can claim them. This mirrors the local path in `input.rs`
    // `handle_key_core`.
    if app.model_picker_preview_hotkey(code, modifiers)? {
        return Ok(true);
    }

    if app.handle_task_pill_key(code, modifiers) {
        return Ok(true);
    }

    // Composer text selection (copy/cut/delete/extend) takes priority over
    // the whole-line Ctrl+X, the Ctrl+C interrupt/quit, and plain arrow moves.
    // Mirrors the local path in `input.rs` `handle_key_core`.
    if crate::tui::app::input_selection::handle_input_selection_key(app, code, modifiers) {
        return Ok(true);
    }

    Ok(false)
}
