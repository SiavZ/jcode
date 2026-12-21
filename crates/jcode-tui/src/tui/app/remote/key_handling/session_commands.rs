// Purpose: Route split, navigation, save, transfer, swarm and workspace commands.
// Invariants: Validate names and preserve pending session state until the server confirms the operation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/split.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// ├── crates/jcode-tui/src/tui/app/remote/workspace.rs
// ├── crates/jcode-tui/src/tui/app/shortcut_hints.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
use super::*;

pub(super) async fn handle(
    app: &mut App,
    remote: &mut RemoteConnection,
    trimmed: &str,
    images: &[(String, String)],
) -> Result<bool> {
    if trimmed == "/clear" {
        app.clear_session(remote).await?;
        return Ok(true);
    }

    if trimmed == "/fork" || trimmed == "/split" {
        app.push_display_message(DisplayMessage::system("Forking session...".to_string()));
        remote.split().await?;
        return Ok(true);
    }

    if trimmed == "/btw" || trimmed.starts_with("/btw ") || trimmed.starts_with("/fork ") {
        let prompt = trimmed
            .strip_prefix("/btw")
            .or_else(|| trimmed.strip_prefix("/fork"))
            .unwrap_or_default()
            .trim();
        if prompt.is_empty() {
            app.push_display_message(DisplayMessage::error("Usage: /btw <question>".to_string()));
            return Ok(true);
        }
        // Enter has already moved the attachments out of the composer. They
        // belong to the forked prompt, not the parent's next message.
        let images = images.to_vec();
        let prepared = input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: prompt.to_string(),
            expanded: prompt.to_string(),
            images,
        };
        route_prepared_input_to_new_remote_session(app, remote, prepared).await?;
        return Ok(true);
    }

    if app.handle_side_command(trimmed) {
        return Ok(true);
    }
    if trimmed == "/todo" || trimmed == "/todos" || trimmed.starts_with("/todos ") {
        app_mod::todos_view::handle_todos_view_command(app, trimmed);
        if crate::tui::is_ssh_remote() {
            remote.request_todos().await?;
        }
        return Ok(true);
    }

    if trimmed == "/observe"
        || trimmed == "/observe on"
        || trimmed == "/observe off"
        || trimmed == "/observe status"
        || trimmed == "/splitview"
        || trimmed == "/splitview on"
        || trimmed == "/splitview off"
        || trimmed == "/splitview status"
        || trimmed == "/split-view"
        || trimmed == "/split-view on"
        || trimmed == "/split-view off"
        || trimmed == "/split-view status"
    {
        let _ = app_mod::commands::handle_session_command(app, trimmed);
        return Ok(true);
    }

    if app_mod::commands::handle_test_command(app, trimmed) {
        return Ok(true);
    }

    if app_mod::commands::handle_disabled_mission_command(app, trimmed) {
        return Ok(true);
    }

    if app_mod::commands::handle_goals_command(app, trimmed) {
        return Ok(true);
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
        return Ok(true);
    }

    if trimmed == "/swarm on" {
        remote
            .set_feature(crate::protocol::FeatureToggle::Swarm, true)
            .await?;
        app.set_swarm_feature_enabled(true);
        app.set_status_notice("Swarm: ON");
        app.push_display_message(DisplayMessage::system(
            "Swarm feature enabled for this session.".to_string(),
        ));
        return Ok(true);
    }

    if trimmed == "/swarm off" {
        remote
            .set_feature(crate::protocol::FeatureToggle::Swarm, false)
            .await?;
        app.set_swarm_feature_enabled(false);
        app.set_status_notice("Swarm: OFF");
        app.push_display_message(DisplayMessage::system(
            "Swarm feature disabled for this session.".to_string(),
        ));
        return Ok(true);
    }

    if trimmed.starts_with("/swarm ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: /swarm [on|off|status]".to_string(),
        ));
        return Ok(true);
    }

    if trimmed == "/resume" || trimmed == "/sessions" || trimmed == "/session" {
        app.open_session_picker();
        app.record_keybinding_slow(crate::tui::app::shortcut_hints::LearnableAction::Resume);
        return Ok(true);
    }

    if trimmed == "/active" {
        app.open_active_sessions_picker();
        return Ok(true);
    }

    if trimmed == "/save" || trimmed.starts_with("/save ") {
        let label = trimmed.strip_prefix("/save").unwrap_or_default().trim();
        let label = if label.is_empty() {
            None
        } else {
            Some(label.to_string())
        };
        if let Err(e) = persist_remote_session_metadata(app, |session| {
            session.mark_saved(label.clone());
        }) {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to save session: {}",
                e
            )));
            return Ok(true);
        }
        // The daemon's in-memory session owns later writes. Without
        // this it would persist `saved: false` on its next save.
        remote.set_session_saved(true, label.clone()).await?;
        crate::tui::session_picker::invalidate_session_list_cache();
        if app.memory_enabled
            && let Err(err) = remote.trigger_memory_extraction().await
        {
            crate::logging::info(&format!(
                "Failed to trigger memory extraction for saved remote session: {}",
                err
            ));
        }
        let name = app.session.display_name().to_string();
        let msg = if let Some(ref lbl) = app.session.save_label {
            format!(
                "📌 Session {} saved as \"{}\". It will appear at the top of /resume.",
                name, lbl,
            )
        } else {
            format!(
                "📌 Session {} saved. It will appear at the top of /resume.",
                name,
            )
        };
        app.push_display_message(DisplayMessage::system(msg));
        app.set_status_notice("Session saved");
        return Ok(true);
    }

    if trimmed == "/unsave" {
        if let Err(e) = persist_remote_session_metadata(app, |session| {
            session.unmark_saved();
        }) {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to save session: {}",
                e
            )));
            return Ok(true);
        }
        remote.set_session_saved(false, None).await?;
        crate::tui::session_picker::invalidate_session_list_cache();
        let name = app.session.display_name().to_string();
        app.push_display_message(DisplayMessage::system(format!(
            "Removed bookmark from session {}.",
            name,
        )));
        app.set_status_notice("Bookmark removed");
        return Ok(true);
    }

    if trimmed == "/rename" || trimmed.starts_with("/rename ") {
        let title = trimmed.strip_prefix("/rename").unwrap_or_default().trim();
        if title.is_empty() {
            app.push_display_message(DisplayMessage::error(
                "Usage: /rename <session name> or /rename --clear".to_string(),
            ));
            return Ok(true);
        }

        if title == "--clear" {
            remote.rename_session(None).await?;
            app.set_status_notice("Clearing session name...");
            return Ok(true);
        }

        remote.rename_session(Some(title.to_string())).await?;
        app.set_status_notice("Renaming session...");
        return Ok(true);
    }

    if trimmed == "/transfer" {
        if app.pending_transfer_request {
            app.push_display_message(DisplayMessage::system(
                "A transfer is already pending.".to_string(),
            ));
            app.set_status_notice("Transfer already pending");
            return Ok(true);
        }

        app.pending_split_label = Some("Transfer".to_string());
        if app.is_processing {
            let pause_message = app_mod::commands::transfer_pause_message();
            let pause_display = pause_message.clone();
            match remote
                .soft_interrupt(pause_message, Vec::new(), false)
                .await
            {
                Ok(request_id) => {
                    app.track_pending_soft_interrupt(request_id, pause_display);
                    app.pending_transfer_request = true;
                    app.push_display_message(DisplayMessage::system(
                                    "Queued /transfer. The current session will be asked to pause, then the compacted handoff will open in a new window."
                                        .to_string(),
                                ));
                    app.set_status_notice("Transfer queued after current turn");
                }
                Err(error) => {
                    app.pending_split_label = None;
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to queue transfer pause: {}",
                        error
                    )));
                    app.set_status_notice("Transfer queue failed");
                }
            }
        } else {
            app.push_display_message(DisplayMessage::system("Preparing transfer...".to_string()));
            begin_remote_split_launch(app, "Transfer");
            if let Err(error) = remote.transfer().await {
                finish_remote_split_launch(app);
                app.pending_split_label = None;
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to launch transfer session: {}",
                    error
                )));
                app.set_status_notice("Transfer launch failed");
            }
        }
        return Ok(true);
    }

    if handle_workspace_command(app, remote, trimmed).await? {
        return Ok(true);
    }

    Ok(false)
}
