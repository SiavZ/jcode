//! The single dispatch table for slash commands that run entirely inside this
//! process.
//!
//! There used to be two hand-maintained copies of this chain: one in the local
//! TUI submit path and one for a remote client whose connection had dropped.
//! They drifted, so commands like `/cancel`, `/ssh`, `/productivity`, and
//! `/model-status` silently did nothing in the remote-disconnected case while
//! working locally. Both call sites now share this list, so adding a handler
//! here makes it reachable from every in-process entry point at once.

use super::App;

/// These commands belong to the terminal displaying the remote session. Saved
/// display preferences intentionally stay on the client, never on the VM.
pub(super) fn ssh_presentation_command(input: &str) -> bool {
    matches!(
        input.split_whitespace().next().unwrap_or(""),
        "/cancel"
            | "/stop"
            | "/help"
            | "/?"
            | "/commands"
            | "/todos"
            | "/todo"
            | "/side"
            | "/diff"
            | "/keys"
            | "/keybindings"
            | "/alignment"
            | "/latex"
            | "/reasoning"
            | "/thinking"
            | "/thinking-display"
            | "/compact-notifications"
            | "/show-agentgrep-output"
            | "/tool-call-details"
            | "/colors"
            | "/color"
            | "/cls"
            | "/clear-view"
            | "/id"
            | "/version"
            | "/changelog"
            | "/hotkeys"
            | "/subscribe"
            | "/hosted"
            | "/update-sim"
            | "/onboarding-preview"
            | "/observe"
            | "/splitview"
            | "/split-view"
            | "/jarvis"
            | "/voice"
            | "/dictate"
            | "/dictation"
            | "/terminal-setup"
            | "/debug-visual"
            | "/screenshot-mode"
            | "/screenshot"
            | "/record"
            | "/feedback"
            | "/support"
    )
}

pub(super) fn handle_ssh_presentation_command(app: &mut App, input: &str) -> bool {
    if !crate::tui::is_ssh_remote() || !ssh_presentation_command(input) {
        return false;
    }
    if matches!(input, "/subscribe" | "/hosted") {
        app.show_subscribe_pitch();
        return true;
    }
    if matches!(input, "/cls" | "/clear-view") {
        app.clear_view_keep_context();
        return true;
    }
    if matches!(input, "/id" | "/version" | "/changelog") {
        return super::state_ui::handle_info_command(app, input);
    }
    if matches!(
        input.split_whitespace().next(),
        Some("/update-sim" | "/onboarding-preview")
    ) {
        return super::tui_lifecycle_runtime::handle_dev_command(app, input);
    }
    super::commands::handle_observe_command(app, input)
        || super::split_view::handle_split_view_command(app, input)
        || super::commands::handle_dictation_command(app, input)
        || app.handle_terminal_setup_command(input)
        || super::debug::handle_debug_command(app, input)
        || super::commands::handle_feedback_command(app, input)
        || super::support::handle_support_command(app, input)
        || super::commands::handle_cancel_command(app, input)
        || app.handle_hotkeys_command(input)
        || app.handle_side_command(input)
        || super::todos_view::handle_todos_view_command(app, input)
        || super::commands::handle_help_command(app, input)
        || super::commands::handle_diff_command(app, input)
        || super::commands::handle_keys_command(app, input)
        || super::commands::handle_display_settings_command(app, input)
        || super::commands::handle_latex_command(app, input)
        || super::commands_colors::handle_colors_command(app, input)
}

/// Local-only operations must not interpret the remote session's paths or IDs
/// against the laptop. Wire-backed commands are handled before local dispatch.
pub(super) fn ssh_unsupported_command(input: &str) -> bool {
    let mut words = input.split_whitespace();
    let command = words.next().unwrap_or("");
    if command.starts_with('!') {
        return true;
    }
    if matches!(command, "/account" | "/accounts") {
        return input
            .split_whitespace()
            .any(|word| matches!(word, "add" | "remove" | "delete" | "logout"));
    }
    if command == "/fast" && words.next() == Some("default") {
        return true;
    }
    matches!(
        command,
        "/plugin"
            | "/logout"
            | "/auth"
            | "/config"
            | "/permissions"
            | "/permission"
            | "/agents"
            | "/swarm-prompt"
            | "/theme"
            | "/telemetry"
            | "/ssh"
            | "/remote"
            | "/resume"
            | "/sessions"
            | "/session"
            | "/active"
            | "/catchup"
            | "/back"
            | "/save"
            | "/unsave"
            | "/transcript"
            | "/open"
            | "/file"
            | "/selfdev"
            | "/new-terminal"
            | "/reload"
            | "/client-reload"
            | "/restart"
            | "/rebuild"
            | "/update"
            | "/update-rehearsal"
            | "/onboarding-sim"
            | "/usage"
            | "/reset"
            | "/subscription"
            | "/fix"
            | "/poke"
            | "/improve"
            | "/refactor"
            | "/productivity"
            | "/wrapped"
            | "/stats"
            | "/log"
            | "/cache"
            | "/initiatives"
            | "/goals"
            | "/debug-fixture"
            | "/subagent-model"
            | "/z"
            | "/zz"
            | "/zzz"
            | "/zstatus"
            | "/autoreview"
            | "/autojudge"
            | "/review"
            | "/judge"
            | "/subagent"
            | "/fork"
            | "/split"
            | "/btw"
            | "/transfer"
            | "/desktop"
            | "/workspace"
    )
}

/// Return true after explaining why a laptop-local action is unavailable.
pub(super) fn ssh_local_action_blocked(app: &mut App, action: &str) -> bool {
    if !crate::tui::is_ssh_remote() {
        return false;
    }
    let host = crate::tui::ssh_remote_host().unwrap_or_else(|| "the remote host".to_string());
    let notice = format!(
        "{action} is unavailable in SSH mode. Nothing was changed on this computer. \
         Connect to {host} with SSH and run jcode there for remote setup or file/session operations. \
         Prompts and server-side tools remain available here."
    );
    app.set_status_notice(notice.clone());
    app.push_display_message(super::DisplayMessage::system(notice));
    true
}

/// Use before connected-remote dispatch as well as the disconnected fallback.
pub(super) fn handle_ssh_unsupported_command(app: &mut App, input: &str) -> bool {
    if app.handle_ssh_login_command(input) {
        return true;
    }
    ssh_unsupported_command(input)
        && ssh_local_action_blocked(
            app,
            input.split_whitespace().next().unwrap_or("This action"),
        )
}

/// Run `trimmed` against every locally handled slash command.
///
/// Returns whether the input contains a known slash command at a safe token
/// boundary. This is intentionally registry-aware so paths and URLs remain
/// ordinary prompt text.
pub(super) fn contains_registered_slash_command(input: &str) -> bool {
    let names: Vec<_> = super::registered_command_names().collect();
    !super::slash_command_parser::find_known_commands(input, &names).is_empty()
}

/// Returns `true` when a handler claimed the input. Callers own presentation
/// concerns (clearing the input line, telemetry) because those differ between
/// the local and remote entry points.
pub(super) fn dispatch_local_command(app: &mut App, trimmed: &str) -> bool {
    let names: Vec<_> = super::registered_command_names().collect();
    let matches = super::slash_command_parser::find_known_commands(trimmed, &names);
    if matches.first().is_some_and(|command| command.start > 0) || matches.len() > 1 {
        return dispatch_command_sequence(app, trimmed, &matches);
    }

    dispatch_single_local_command(app, trimmed)
}

fn dispatch_command_sequence(
    app: &mut App,
    input: &str,
    matches: &[super::slash_command_parser::SlashCommandMatch],
) -> bool {
    let prefix = input[..matches[0].start].trim();
    let mut handled = false;

    for (index, command) in matches.iter().enumerate() {
        let end = matches
            .get(index + 1)
            .map_or(input.len(), |next| next.start);
        let args = input[command.name_end..end].trim();
        let command_text = if index == 0 && !prefix.is_empty() {
            if args.is_empty() {
                format!("{} {}", &input[command.start..command.name_end], prefix)
            } else {
                format!(
                    "{} {} {}",
                    &input[command.start..command.name_end],
                    prefix,
                    args
                )
            }
        } else {
            input[command.start..end].trim().to_string()
        };

        handled |= dispatch_single_local_command(app, &command_text);
    }

    handled
}

fn dispatch_single_local_command(app: &mut App, trimmed: &str) -> bool {
    let handled = try_local_command(app, trimmed);
    if handled && let Some(action) = App::builtin_action(trimmed) {
        app.note_client_action(action);
    }
    handled
}

fn try_local_command(app: &mut App, trimmed: &str) -> bool {
    if super::agent_profiles::agent_profile_args(trimmed).is_some() {
        app.push_display_message(super::DisplayMessage::error(
            "/agent requires a connected jcode server. Reconnect and retry; no profile was changed.",
        ));
        return true;
    }
    if handle_ssh_unsupported_command(app, trimmed) {
        return true;
    }
    // Anything not explicitly audited as presentation-only must stay on the
    // remote dispatcher. In particular, a disconnected client must not fall
    // back to local session/model/storage handlers for a remote command.
    if crate::tui::is_ssh_remote() {
        if handle_ssh_presentation_command(app, trimmed) {
            return true;
        }
        if trimmed.starts_with('/') {
            return ssh_local_action_blocked(app, "This command's local fallback");
        }
        return false;
    }
    app.handle_side_command(trimmed)
        || super::commands::handle_cancel_command(app, trimmed)
        || super::commands::handle_help_command(app, trimmed)
        || super::commands::handle_keys_command(app, trimmed)
        || super::commands::handle_ssh_command(app, trimmed)
        // `/test`, `/mission`, `/goal`, and `/goals` are dispatched inside
        // `handle_session_command`, so they need no separate entries here.
        || super::commands::handle_session_command(app, trimmed)
        || super::commands_desktop::handle_desktop_command(app, trimmed)
        || super::commands::handle_dictation_command(app, trimmed)
        || super::commands::handle_config_command(app, trimmed)
        || super::commands::handle_latex_command(app, trimmed)
        || super::commands_colors::handle_colors_command(app, trimmed)
        || super::commands::handle_log_command(app, trimmed)
        || super::commands::handle_diff_command(app, trimmed)
        || super::commands::handle_model_status_command(app, trimmed)
        || super::debug::handle_debug_command(app, trimmed)
        || super::model_context::handle_model_command(app, trimmed)
        || app.handle_usage_reset_command(trimmed)
        || super::commands::handle_usage_command(app, trimmed)
        || super::productivity::handle_productivity_command(app, trimmed)
        || super::commands::handle_feedback_command(app, trimmed)
        || super::commands::handle_telemetry_command(app, trimmed)
        || super::support::handle_support_command(app, trimmed)
        || super::state_ui::handle_info_command(app, trimmed)
        || super::auth::handle_auth_command(app, trimmed)
        || super::tui_lifecycle_runtime::handle_dev_command(app, trimmed)
        || app.handle_update_rehearsal_command(trimmed)
}

/// Environment-mode tests run in their own process, so parallel local-mode
/// tests never observe an SSH flag or another test's temporary home.
#[cfg(test)]
pub(super) fn ssh_test_runs_in_child(test_name: &str) -> bool {
    if jcode_env::var("JCODE_SSH_UI_TEST").as_deref() == Ok(test_name) {
        return false;
    }
    let home = tempfile::tempdir().expect("isolated SSH test home");
    let output = jcode_env::command(std::env::current_exe().unwrap())
        .arg(test_name)
        .arg("--test-threads=1")
        .arg("--nocapture")
        .env("JCODE_SSH_UI_TEST", test_name)
        .env("JCODE_SSH_REMOTE", "test-remote")
        .env("JCODE_HOME", home.path())
        .output()
        .expect("run isolated SSH test");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

#[cfg(test)]
mod tests;
