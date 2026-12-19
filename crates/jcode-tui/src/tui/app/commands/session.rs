// Purpose: Route session, cloud, release, plan, memory, swarm, rewind, poke and transfer slash commands to their handlers.
// Invariants: A cloud move saves the session first and moves nothing if that save fails, and /remote-release is matched before the /remote parser.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands/goals.rs
// ├── crates/jcode-tui/src/tui/app/commands/metadata.rs
// ├── crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/commands/release.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve.rs
// ├── crates/jcode-tui/src/tui/app/commands_improve/prompts.rs
// ├── crates/jcode-tui/src/tui/app/commands_manual_subagent.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/commands_plan.rs
// ├── crates/jcode-tui/src/tui/app/commands_remote.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/shortcut_hints.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/terminal_setup_command.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop.rs
// └── crates/jcode-tui/src/tui/app/todos_view/panel.rs
use super::*;

pub(in crate::tui::app) fn handle_session_command(app: &mut App, trimmed: &str) -> bool {
    if handle_subagent_model_command(app, trimmed)
        || app.handle_hotkeys_command(trimmed)
        || app.handle_terminal_setup_command(trimmed)
        || handle_subagent_command(app, trimmed)
        || handle_observe_command(app, trimmed)
        || handle_todos_view_command(app, trimmed)
        || app.handle_timed_loop(trimmed)
        || super::super::commands_overnight::handle_overnight_command(app, trimmed)
        || super::super::split_view::handle_split_view_command(app, trimmed)
        || handle_btw_command(app, trimmed)
        || handle_fork_command(app, trimmed)
        || handle_transcript_command(app, trimmed)
        || handle_git_command(app, trimmed)
        || handle_catchup_command(app, trimmed)
        || handle_back_command(app, trimmed)
        || handle_autoreview_command_local(app, trimmed)
        || handle_autojudge_command_local(app, trimmed)
        || handle_review_command_local(app, trimmed)
        || handle_judge_command_local(app, trimmed)
        || handle_selfdev_command(app, trimmed)
    {
        return true;
    }

    if super::super::commands_cloud::parse_cloud_command(trimmed).is_some() {
        let session_id = active_session_id(app);
        if matches!(
            super::super::commands_cloud::parse_cloud_command(trimmed),
            Some(
                super::super::commands_cloud::CloudCommand::Move { .. }
                    | super::super::commands_cloud::CloudCommand::MoveSelected { .. }
            )
        ) && let Err(error) = app.session.save_prepared()
        {
            app.push_display_message(DisplayMessage::error(format!(
                "Could not save this session before moving it: {error}. Nothing moved."
            )));
            return true;
        }
        super::super::commands_cloud::handle_cloud_command(app, trimmed, &session_id);
        return true;
    }

    if trimmed == "/commit" {
        handle_commit_command_local(app);
        return true;
    }

    if trimmed == "/merge" {
        handle_merge_command_local(app);
        return true;
    }

    if trimmed == "/merge-remote-release" {
        handle_merge_remote_release_command_local(app);
        return true;
    }

    if trimmed == "/commit-push" || trimmed == "/commit-and-push" {
        handle_commit_push_command_local(app);
        return true;
    }

    if matches!(
        trimmed,
        "/fast-release" | "/cut-release" | "/commit-push-release"
    ) {
        handle_fast_release_command_local(app);
        return true;
    }

    if trimmed == "/fast-macos-release" {
        handle_fast_macos_release_command_local(app);
        return true;
    }

    if trimmed == "/remote-release" {
        handle_remote_release_command_local(app);
        return true;
    }

    // After `/remote-release`: the parser claims only `/remote` + whitespace/end.
    if super::super::commands_remote::handle_remote_command(app, trimmed) {
        return true;
    }

    if trimmed == "/triage" || trimmed.starts_with("/triage ") {
        let rest = trimmed.strip_prefix("/triage").unwrap_or("");
        handle_triage_command_local(app, rest);
        return true;
    }

    if trimmed == "/resume" || trimmed == "/sessions" || trimmed == "/session" {
        app.open_session_picker();
        app.record_keybinding_slow(super::super::shortcut_hints::LearnableAction::Resume);
        return true;
    }

    if trimmed == "/active" {
        app.open_active_sessions_picker();
        return true;
    }

    if let Some(command) = parse_plan_command(trimmed) {
        handle_plan_command_local(app, command);
        return true;
    }

    if let Some(command) = parse_improve_command(trimmed) {
        match command {
            Ok(command) => handle_improve_command_local(app, command),
            Err(error) => app.push_display_message(DisplayMessage::error(error)),
        }
        return true;
    }

    if let Some(command) = parse_refactor_command(trimmed) {
        match command {
            Ok(command) => handle_refactor_command_local(app, command),
            Err(error) => app.push_display_message(DisplayMessage::error(error)),
        }
        return true;
    }

    if trimmed == "/clear" {
        reset_current_session(app);
        return true;
    }

    if trimmed == "/cls" || trimmed == "/clear-view" {
        app.clear_view_keep_context();
        return true;
    }
    if metadata::handle_metadata_command(app, trimmed) {
        return true;
    }

    if trimmed == "/memory status" {
        let default_enabled = crate::config::config().features.memory;
        app.push_display_message(DisplayMessage::system(format!(
            "Memory feature: {} (config default: {})",
            if app.memory_enabled {
                "enabled"
            } else {
                "disabled"
            },
            if default_enabled {
                "enabled"
            } else {
                "disabled"
            }
        )));
        return true;
    }

    if trimmed == "/memory" {
        let new_state = !app.memory_enabled;
        app.set_memory_feature_enabled(new_state);
        let label = if new_state { "ON" } else { "OFF" };
        app.set_status_notice(format!("Memory: {}", label));
        app.push_display_message(DisplayMessage::system(format!(
            "Memory feature {} for this session.",
            if new_state { "enabled" } else { "disabled" }
        )));
        return true;
    }

    if trimmed == "/memory on" {
        app.set_memory_feature_enabled(true);
        app.set_status_notice("Memory: ON");
        app.push_display_message(DisplayMessage::system(
            "Memory feature enabled for this session.".to_string(),
        ));
        return true;
    }

    if trimmed == "/memory off" {
        app.set_memory_feature_enabled(false);
        app.set_status_notice("Memory: OFF");
        app.push_display_message(DisplayMessage::system(
            "Memory feature disabled for this session.".to_string(),
        ));
        return true;
    }

    if trimmed.starts_with("/memory ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: /memory [on|off|status]".to_string(),
        ));
        return true;
    }

    if handle_test_command(app, trimmed) {
        return true;
    }

    if handle_disabled_mission_command(app, trimmed) {
        return true;
    }

    if handle_goals_command(app, trimmed) {
        return true;
    }

    if trimmed == "/swarm" || trimmed == "/swarm status" {
        let default_enabled = crate::config::config().features.swarm;
        app.push_display_message(DisplayMessage::system(format!(
            "Swarm feature: {} (config default: {})",
            if app.swarm_enabled {
                "enabled"
            } else {
                "disabled"
            },
            if default_enabled {
                "enabled"
            } else {
                "disabled"
            }
        )));
        return true;
    }

    if trimmed == "/swarm on" {
        app.set_swarm_feature_enabled(true);
        app.set_status_notice("Swarm: ON");
        app.push_display_message(DisplayMessage::system(
            "Swarm feature enabled for this session.".to_string(),
        ));
        return true;
    }

    if trimmed == "/swarm off" {
        app.set_swarm_feature_enabled(false);
        app.set_status_notice("Swarm: OFF");
        app.push_display_message(DisplayMessage::system(
            "Swarm feature disabled for this session.".to_string(),
        ));
        return true;
    }

    if trimmed.starts_with("/swarm ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: /swarm [on|off|status]".to_string(),
        ));
        return true;
    }

    if trimmed == "/rewind undo" {
        app.undo_local_rewind();
        return true;
    }

    if trimmed == "/rewind" {
        app.open_rewind_dialog_local();
        return true;
    }

    if let Some(num_str) = trimmed.strip_prefix("/rewind ") {
        let num_str = num_str.trim();
        let targets = app.session.rewind_target_stored_indices();
        let visible_count = targets.len();
        match num_str.parse::<usize>() {
            Ok(n) if n > 0 && n <= visible_count => {
                app.rewind_local_to_message(n);
            }
            Ok(n) => {
                app.push_display_message(DisplayMessage::error(format!(
                    "Invalid message number: {}. Valid range: 1-{}",
                    n, visible_count
                )));
            }
            Err(_) => {
                app.push_display_message(DisplayMessage::error(format!(
                    "Usage: /rewind N where N is a message number (1-{})",
                    visible_count
                )));
            }
        }
        return true;
    }

    if let Some(command) = parse_poke_command(trimmed) {
        match command {
            Err(error) => app.push_display_message(DisplayMessage::error(error)),
            Ok(PokeCommand::Status) => {
                app.push_display_message(DisplayMessage::system(poke_status_message(app)));
            }
            Ok(PokeCommand::Off) => {
                let cleared = disable_auto_poke(app);
                app.set_status_notice("Poke: OFF");
                app.push_display_message(DisplayMessage::system(poke_disabled_message(cleared)));
            }
            Ok(PokeCommand::Trigger | PokeCommand::On) => {
                activate_auto_poke_local(app);
            }
        }

        return true;
    }

    if trimmed == "/transfer" {
        if app.is_remote {
            app.push_display_message(DisplayMessage::error(
                "/transfer requires an active connected session in remote mode.".to_string(),
            ));
        } else {
            handle_transfer_command_local(app);
        }
        return true;
    }

    if trimmed.starts_with("/transfer ") {
        app.push_display_message(DisplayMessage::error("Usage: /transfer".to_string()));
        return true;
    }

    false
}
