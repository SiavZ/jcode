// Purpose: Dispatch release and triage prompts, compaction, pending login input and premium mode changes.
// Invariants: Queue workflow prompts behind active work and propagate compaction errors to the caller.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/workflow_commands.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/workflow_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
use super::*;

pub(super) async fn handle(
    app: &mut App,
    remote: &mut RemoteConnection,
    trimmed: &str,
) -> Result<bool> {
    if trimmed == "/commit"
        || trimmed == "/merge"
        || trimmed == "/merge-remote-release"
        || trimmed == "/commit-push"
        || trimmed == "/commit-and-push"
        || trimmed == "/fast-release"
        || trimmed == "/fast-macos-release"
        || trimmed == "/remote-release"
        || trimmed == "/cut-release"
        || trimmed == "/commit-push-release"
        || trimmed == "/triage"
        || trimmed.starts_with("/triage ")
    {
        let is_triage = trimmed == "/triage" || trimmed.starts_with("/triage ");
        let is_fast_release = matches!(
            trimmed,
            "/fast-release" | "/cut-release" | "/commit-push-release"
        );
        let is_remote_release = trimmed == "/remote-release";
        let is_fast_macos_release = trimmed == "/fast-macos-release";
        let is_merge = trimmed == "/merge";
        let is_merge_remote_release = trimmed == "/merge-remote-release";
        let is_push = matches!(trimmed, "/commit-push" | "/commit-and-push");
        let prompt = if is_merge_remote_release {
            app_mod::commands::build_merge_remote_release_prompt()
        } else if is_merge {
            app_mod::commands::build_merge_prompt()
        } else if is_triage {
            app_mod::commands::build_triage_prompt(
                trimmed.strip_prefix("/triage").unwrap_or_default(),
            )
        } else if is_fast_macos_release {
            app_mod::commands::build_fast_macos_release_prompt()
        } else if is_fast_release {
            app_mod::commands::build_fast_release_prompt()
        } else if is_remote_release {
            app_mod::commands::build_remote_release_prompt()
        } else if is_push {
            app_mod::commands::build_commit_push_prompt()
        } else {
            app_mod::commands::build_commit_prompt()
        };
        let launch_notice = |interrupted: bool| {
            if is_merge_remote_release {
                app_mod::commands::merge_remote_release_launch_notice(interrupted)
            } else if is_merge {
                app_mod::commands::merge_launch_notice(interrupted)
            } else if is_triage {
                app_mod::commands::triage_launch_notice(interrupted)
            } else if is_fast_macos_release {
                app_mod::commands::fast_macos_release_launch_notice(interrupted)
            } else if is_fast_release {
                app_mod::commands::fast_release_launch_notice(interrupted)
            } else if is_remote_release {
                app_mod::commands::remote_release_launch_notice(interrupted)
            } else if is_push {
                app_mod::commands::commit_push_launch_notice(interrupted)
            } else {
                app_mod::commands::commit_launch_notice(interrupted)
            }
        };
        let cmd_label = if is_merge_remote_release {
            "/merge-remote-release"
        } else if is_merge {
            "/merge"
        } else if is_triage {
            "/triage"
        } else if is_fast_macos_release {
            "/fast-macos-release"
        } else if is_fast_release {
            "/fast-release"
        } else if is_remote_release {
            "/remote-release"
        } else if is_push {
            "/commit-push"
        } else {
            "/commit"
        };
        if app.is_processing {
            app.push_display_message(DisplayMessage::system(launch_notice(true)));
            match remote
                .soft_interrupt(prompt.clone(), Vec::new(), false)
                .await
            {
                Ok(request_id) => {
                    app.track_pending_soft_interrupt(request_id, prompt);
                    app.set_status_notice(format!("Interrupting for {}...", cmd_label));
                }
                Err(error) => {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to start {}: {}",
                        cmd_label, error
                    )));
                    app.set_status_notice(format!("{} failed", cmd_label));
                }
            }
        } else {
            app.push_display_message(DisplayMessage::system(launch_notice(false)));
            input_dispatch::begin_remote_send(
                app,
                remote,
                prompt,
                Vec::new(),
                false,
                None,
                false,
                0,
            )
            .await?;
        }
        return Ok(true);
    }

    if let Some(rest) = crate::tui::app::commands::compact_args(trimmed) {
        app_mod::commands::handle_remote_compact_command(app, remote, rest).await?;
        return Ok(true);
    }

    if app.pending_login.is_some() {
        app.input = trimmed.to_string();
        app.cursor_pos = app.input.len();
        app.submit_input();
        return Ok(true);
    }

    if trimmed == "/z" || trimmed == "/zz" || trimmed == "/zzz" {
        use crate::provider::copilot::PremiumMode;
        let current = app.provider.premium_mode();

        if trimmed == "/z" {
            app.provider.set_premium_mode(PremiumMode::Normal);
            let _ = remote.set_premium_mode(PremiumMode::Normal as u8).await;
            let _ = crate::config::Config::set_copilot_premium(None);
            app.set_status_notice("Premium: normal");
            app.push_display_message(DisplayMessage::system(
                "Premium request mode reset to normal. (saved to config)".to_string(),
            ));
            return Ok(true);
        }

        let mode = if trimmed == "/zzz" {
            PremiumMode::Zero
        } else {
            PremiumMode::OnePerSession
        };
        if current == mode {
            app.provider.set_premium_mode(PremiumMode::Normal);
            let _ = remote.set_premium_mode(PremiumMode::Normal as u8).await;
            let _ = crate::config::Config::set_copilot_premium(None);
            app.set_status_notice("Premium: normal");
            app.push_display_message(DisplayMessage::system(
                "Premium request mode reset to normal. (saved to config)".to_string(),
            ));
        } else {
            app.provider.set_premium_mode(mode);
            let _ = remote.set_premium_mode(mode as u8).await;
            let config_val = match mode {
                PremiumMode::Zero => "zero",
                PremiumMode::OnePerSession => "one",
                PremiumMode::Normal => "normal",
            };
            let _ = crate::config::Config::set_copilot_premium(Some(config_val));
            let label = match mode {
                PremiumMode::OnePerSession => "one premium per session",
                PremiumMode::Zero => "zero premium requests",
                PremiumMode::Normal => "normal",
            };
            app.set_status_notice(format!("Premium: {}", label));
            app.push_display_message(DisplayMessage::system(format!(
                "Premium mode: {}. Toggle off with /z. (saved to config)",
                label,
            )));
        }
        return Ok(true);
    }

    Ok(false)
}
