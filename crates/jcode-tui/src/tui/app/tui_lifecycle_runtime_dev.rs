// Purpose: Dispatch update simulations, onboarding previews and development reload controls.
// Invariants: Keep simulated updates separate from installation and preserve input on real reloads.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_dev.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/config/config_preferences.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// └── crates/jcode-tui/src/tui/app/update_sim.rs
use super::*;

pub(in crate::tui::app) fn handle_dev_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed == "/update-sim" || trimmed.starts_with("/update-sim ") {
        let stage = trimmed.strip_prefix("/update-sim").unwrap_or("").trim();
        let simulated_version = "v99.0.0-simulated";
        let status = match stage {
            "" => {
                app.restart_update_simulator();
                app.push_display_message(DisplayMessage::system(
                    "Update simulator started. It will automatically play the complete receive → download → install → restart experience. Press Alt+_ anytime to replay. Nothing real will be changed."
                        .to_string(),
                ));
                return true;
            }
            "available" => crate::bus::UpdateStatus::Available {
                current: jcode_build_meta::version().to_string(),
                latest: simulated_version.to_string(),
            },
            "download" | "downloading" => crate::bus::UpdateStatus::Downloading {
                version: simulated_version.to_string(),
                downloaded: 37 * 1_048_576,
                total: Some(100 * 1_048_576),
            },
            "install" | "installing" => crate::bus::UpdateStatus::Installing {
                version: simulated_version.to_string(),
            },
            "done" | "installed" => crate::bus::UpdateStatus::Installed {
                version: simulated_version.to_string(),
            },
            "error" => crate::bus::UpdateStatus::Error(
                "Simulated network interruption (no real update was attempted)".to_string(),
            ),
            "reset" | "off" => crate::bus::UpdateStatus::UpToDate,
            _ => {
                app.push_display_message(DisplayMessage::system(
                    "Usage: `/update-sim [available|download|install|done|error|reset]`. This preview never downloads, installs, or restarts anything."
                        .to_string(),
                ));
                return true;
            }
        };
        app.handle_update_status(status);
        app.push_display_message(DisplayMessage::system(format!(
            "Update simulator: **{}**. Try `/update-sim download`, then `install`, `done`, or `error`. Use `reset` to clear it. Nothing real was changed.",
            if stage.is_empty() { "available" } else { stage }
        )));
        return true;
    }

    if trimmed == "/onboarding-sim"
        || trimmed == "/onboarding-sim on"
        || trimmed == "/onboarding-sim off"
        || trimmed == "/onboarding-sim status"
    {
        let mode = trimmed.strip_prefix("/onboarding-sim").unwrap_or("").trim();
        match mode {
            "status" => {
                let status = if app.onboarding_sim_active() {
                    "on"
                } else {
                    "off"
                };
                app.push_display_message(DisplayMessage::system(format!(
                    "Onboarding rehearsal is {status}. Alt+5 starts it over; Cmd+5 toggles it; `/onboarding-sim on` / `off` also work. It runs the real first-run flow as if jcode were new on this machine. Esc skips onboarding, as it does for new users."
                )));
            }
            "" | "on" => {
                app.start_onboarding_simulator();
            }
            "off" => {
                app.stop_onboarding_simulator();
                app.push_display_message(DisplayMessage::system(
                    "Onboarding rehearsal stopped.".to_string(),
                ));
            }
            _ => unreachable!("guarded by command matcher"),
        }
        return true;
    }

    if trimmed.starts_with("/onboarding-sim ") {
        app.push_display_message(DisplayMessage::system(
            "Usage: `/onboarding-sim`, `/onboarding-sim on`, `/onboarding-sim off`, or `/onboarding-sim status`. (Alt+5 resets and opens it; Cmd+5 toggles it.)".to_string(),
        ));
        return true;
    }

    if trimmed == "/onboarding-preview"
        || trimmed == "/onboarding-preview on"
        || trimmed == "/onboarding-preview off"
        || trimmed == "/onboarding-preview status"
    {
        let mode = trimmed
            .strip_prefix("/onboarding-preview")
            .unwrap_or("")
            .trim();
        if mode == "status" {
            let status = if app.onboarding_preview_mode {
                "on"
            } else {
                "off"
            };
            app.push_display_message(DisplayMessage::system(format!(
                "Onboarding preview is {}. Use /onboarding-preview on to mimic the first-run empty screen, or /onboarding-preview off to return to this session.",
                status
            )));
            return true;
        }

        if app.is_processing {
            app.push_display_message(DisplayMessage::system(
                "Onboarding preview is only available while idle.".to_string(),
            ));
            app.set_status_notice("Onboarding preview unavailable while busy");
            return true;
        }

        let enable = match mode {
            "" | "on" => true,
            "off" => false,
            _ => unreachable!("guarded by command matcher"),
        };
        app.onboarding_preview_mode = enable;
        if enable {
            app.input.clear();
            app.cursor_pos = 0;
            app.clear_input_undo_history();
            app.follow_chat_bottom();
            app.request_full_repaint();
            app.set_status_notice("Onboarding preview: on");
        } else {
            app.request_full_repaint();
            app.set_status_notice("Onboarding preview: off");
        }
        return true;
    }

    if trimmed.starts_with("/onboarding-preview ") {
        app.push_display_message(DisplayMessage::system(
            "Usage: `/onboarding-preview`, `/onboarding-preview on`, `/onboarding-preview off`, or `/onboarding-preview status`.".to_string(),
        ));
        return true;
    }

    if trimmed == "/reload" {
        if !app.has_newer_binary() {
            app.push_display_message(DisplayMessage {
                role: "system".to_string(),
                content: "No newer binary found. Nothing to reload.\nUse /rebuild to build a new version.".to_string(),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
            return true;
        }
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: "Reloading with newer binary...".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        app.session.provider_session_id = app.provider_session_id.clone();
        app.session
            .set_status(crate::session::SessionStatus::Reloaded);
        let _ = app.session.save();
        app.save_input_for_reload(&app.session.id.clone());
        app.reload_requested = Some(app.session.id.clone());
        app.should_quit = true;
        return true;
    }

    if trimmed == "/restart" {
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: "Restarting jcode (same binary, session preserved)...".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        app.session.provider_session_id = app.provider_session_id.clone();
        app.session
            .set_status(crate::session::SessionStatus::Reloaded);
        let _ = app.session.save();
        app.save_input_for_reload(&app.session.id.clone());
        app.restart_requested = Some(app.session.id.clone());
        app.should_quit = true;
        return true;
    }

    if trimmed == "/rebuild" {
        app.start_background_client_rebuild(app.session.id.clone());
        return true;
    }

    if let Some(parsed) = App::parse_update_command_channel(trimmed) {
        match parsed {
            Ok(explicit_channel) => {
                app.start_background_client_update_with_channel(
                    app.session.id.clone(),
                    explicit_channel,
                );
            }
            Err(usage) => {
                app.set_status_notice(usage);
            }
        }
        return true;
    }

    if trimmed == "/z" || trimmed == "/zz" || trimmed == "/zzz" || trimmed == "/zstatus" {
        use crate::provider::copilot::PremiumMode;
        let current = app.provider.premium_mode();

        if trimmed == "/zstatus" {
            let label = match current {
                PremiumMode::Normal => "normal",
                PremiumMode::OnePerSession => "one premium per session",
                PremiumMode::Zero => "zero premium requests",
            };
            let env = jcode_env::var("JCODE_COPILOT_PREMIUM").ok();
            let env_label = match env.as_deref() {
                Some("0") => "0 (zero)",
                Some("1") => "1 (one per session)",
                _ => "unset (normal)",
            };
            app.push_display_message(DisplayMessage::system(format!(
                "Premium mode: {}\nEnv JCODE_COPILOT_PREMIUM: {}",
                label, env_label,
            )));
            return true;
        }

        if trimmed == "/z" {
            app.provider.set_premium_mode(PremiumMode::Normal);
            let _ = crate::config::Config::set_copilot_premium(None);
            app.set_status_notice("Premium: normal");
            app.push_display_message(DisplayMessage::system(
                "Premium request mode reset to normal. (saved to config)".to_string(),
            ));
            return true;
        }

        let mode = if trimmed == "/zzz" {
            PremiumMode::Zero
        } else {
            PremiumMode::OnePerSession
        };
        if current == mode {
            app.provider.set_premium_mode(PremiumMode::Normal);
            let _ = crate::config::Config::set_copilot_premium(None);
            app.set_status_notice("Premium: normal");
            app.push_display_message(DisplayMessage::system(
                "Premium request mode reset to normal. (saved to config)".to_string(),
            ));
        } else {
            app.provider.set_premium_mode(mode);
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
        return true;
    }

    false
}
