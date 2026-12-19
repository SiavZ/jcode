// Purpose: Process model, usage, account, effort, speed and transport requests.
// Invariants: Use daemon model capabilities and await acknowledgement before treating tier or effort requests as confirmed.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/tiers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
use super::*;

pub(super) async fn handle(
    app: &mut App,
    remote: &mut RemoteConnection,
    trimmed: &str,
) -> Result<bool> {
    if app_mod::model_context::is_refresh_model_list_command(trimmed)
        || matches!(trimmed, "/model refresh" | "/models refresh")
    {
        app.pending_remote_model_refresh_snapshot = Some((
            app.remote_available_entries.clone(),
            app.remote_model_options.clone(),
        ));
        app_mod::local::handle_ui_activity(
            app,
            crate::bus::UiActivity::catalog(
                app.remote_session_id
                    .clone()
                    .or_else(|| Some(app.session.id.clone())),
                "Model List Refresh Started\n\nAsked the remote server to refresh the provider model catalog. Jcode will show the discovered model and route changes when the server responds.",
                Some("Refreshing model list..."),
            ),
        );
        match remote.refresh_models().await {
            Ok(()) => app.set_status_notice("Refreshing model list..."),
            Err(error) => {
                app.pending_remote_model_refresh_snapshot = None;
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to refresh model list: {}",
                    error
                )));
                app.set_status_notice("Model list refresh failed");
            }
        }
        return Ok(true);
    }

    if trimmed == "/model" || trimmed == "/models" {
        // Opening the picker is a read-only UI action. The session
        // bootstrap and explicit `/model refresh` command own
        // catalog I/O; doing it here races startup and briefly
        // replaces the session catalog with remote fallback rows.
        app.open_model_picker();
        return Ok(true);
    }

    if app.handle_usage_reset_command(trimmed) {
        return Ok(true);
    }

    if app_mod::commands::handle_usage_command(app, trimmed) {
        return Ok(true);
    }

    if app_mod::commands::handle_agents_command(app, trimmed) {
        return Ok(true);
    }

    if trimmed.starts_with("/subagent-model") {
        let rest = trimmed
            .strip_prefix("/subagent-model")
            .unwrap_or_default()
            .trim();
        if rest.is_empty() || matches!(rest, "show" | "status") {
            let current_model = app
                .remote_provider_model
                .clone()
                .unwrap_or_else(|| app.provider.model());
            let summary = match app.session.subagent_model.as_deref() {
                Some(model) => format!("fixed {}", model),
                None => format!("inherit current ({})", current_model),
            };
            app.push_display_message(DisplayMessage::system(format!(
                            "Subagent model for this session: {}\n\nUse /subagent-model <name> to pin a model, or /subagent-model inherit to use the current model.",
                            summary
                        )));
            return Ok(true);
        }
        if matches!(rest, "inherit" | "reset" | "clear") {
            let current_model = app
                .remote_provider_model
                .clone()
                .unwrap_or_else(|| app.provider.model());
            remote.set_subagent_model(None).await?;
            app.session.subagent_model = None;
            app.push_display_message(DisplayMessage::system(format!(
                "Subagent model reset to inherit the current model ({}).",
                current_model
            )));
            app.set_status_notice("Subagent model: inherit");
            return Ok(true);
        }
        remote.set_subagent_model(Some(rest.to_string())).await?;
        app.session.subagent_model = Some(rest.to_string());
        app.push_display_message(DisplayMessage::system(format!(
            "Subagent model pinned to {} for this session.",
            rest
        )));
        app.set_status_notice(format!("Subagent model → {}", rest));
        return Ok(true);
    }

    if trimmed.starts_with("/subagent") {
        let rest = trimmed.strip_prefix("/subagent").unwrap_or_default().trim();
        if rest.is_empty() {
            app.push_display_message(DisplayMessage::error(
                            "Usage: /subagent [--type <kind>] [--model <name>] [--continue <session_id>] <prompt>",
                        ));
            return Ok(true);
        }
        match app_mod::commands::parse_manual_subagent_spec(rest) {
            Ok(spec) => {
                if let Some(target) = spec.session_id {
                    remote.message_swarm_member(target, spec.prompt).await?;
                    app.set_status_notice("Message sent to agent");
                    return Ok(true);
                }
                remote
                    .run_subagent(spec.prompt, spec.subagent_type, spec.model, spec.session_id)
                    .await?;
                app.subagent_status = Some("starting subagent".to_string());
                app.set_status_notice("Running subagent");
            }
            Err(error) => {
                app.push_display_message(DisplayMessage::error(format!(
                                "{}\nUsage: /subagent [--type <kind>] [--model <name>] [--continue <session_id>] <prompt>",
                                error
                            )));
            }
        }
        return Ok(true);
    }

    if let Some(model_name) = trimmed.strip_prefix("/model ") {
        let model_name = model_name.trim();
        if model_name.is_empty() {
            app.push_display_message(DisplayMessage::error("Usage: /model <name>"));
            return Ok(true);
        }
        app.upstream_provider = None;
        app.cancel_pending_provider_failover("Provider auto-switch canceled");
        remote.set_model(model_name).await?;
        app.remote_model_switch_in_flight = true;
        return Ok(true);
    }

    if app.handle_timed_loop(trimmed) {
        return Ok(true);
    }

    if trimmed == "/effort" {
        let current = app.remote_reasoning_effort_hint();
        let current = current.as_deref();
        let label = current
            .map(app_mod::effort_display_label)
            .unwrap_or("default");
        let efforts = app.remote_available_efforts();
        if efforts.is_empty() {
            app.push_display_message(DisplayMessage::system(
                "Reasoning effort not available for this provider.".to_string(),
            ));
            return Ok(true);
        }
        let list: Vec<String> = efforts
            .iter()
            .map(|e| {
                if Some(*e) == current {
                    format!("{} <- current", app_mod::effort_display_label(e))
                } else {
                    app_mod::effort_display_label(e).to_string()
                }
            })
            .collect();
        app.push_display_message(DisplayMessage::system(format!(
            "Effort: {}\nAvailable: {}\nUse /effort <level> or {} to change.",
            label,
            list.join(" · "),
            crate::tui::keybind::effort_switch_keys_label()
        )));
        return Ok(true);
    }

    if let Some(level) = trimmed.strip_prefix("/effort ") {
        let level = level.trim();
        if level.is_empty() {
            app.push_display_message(DisplayMessage::error("Usage: /effort <level>"));
            return Ok(true);
        }
        crate::tui::app::remote::effort::request_remote_effort(app, remote, level).await?;
        return Ok(true);
    }

    if matches!(trimmed, "/fast default" | "/fast default status") {
        let default_tier = crate::config::Config::load().provider.openai_service_tier;
        let default_enabled = default_tier.as_deref() == Some("priority");
        let default_label = default_tier
            .as_deref()
            .map(app_mod::service_tier_display_label)
            .unwrap_or("Standard");
        app.push_display_message(DisplayMessage::system(app_mod::fast_mode_default_message(
            default_enabled,
            default_label,
        )));
        return Ok(true);
    }

    if let Some(mode) = trimmed.strip_prefix("/fast default ") {
        let mode = mode.trim().to_ascii_lowercase();
        match mode.as_str() {
            "on" => {
                app_mod::auth::save_openai_fast_setting_local(app, true);
                request_remote_service_tier(app, remote, "priority").await?;
            }
            "off" => {
                app_mod::auth::save_openai_fast_setting_local(app, false);
                request_remote_service_tier(app, remote, "off").await?;
            }
            "status" => {
                let default_tier = crate::config::Config::load().provider.openai_service_tier;
                let default_enabled = default_tier.as_deref() == Some("priority");
                let default_label = default_tier
                    .as_deref()
                    .map(app_mod::service_tier_display_label)
                    .unwrap_or("Standard");
                app.push_display_message(DisplayMessage::system(
                    app_mod::fast_mode_default_message(default_enabled, default_label),
                ));
            }
            _ => {
                app.push_display_message(DisplayMessage::error(
                    "Usage: /fast default [on|off|status]",
                ));
            }
        }
        return Ok(true);
    }

    if matches!(trimmed, "/fast" | "/fast status") {
        let current = app.remote_service_tier.as_deref();
        let enabled = app_mod::service_tier_is_fast(current);
        let current_label = current
            .map(app_mod::service_tier_display_label)
            .unwrap_or("Standard");
        let default_tier = crate::config::Config::load().provider.openai_service_tier;
        let default_enabled = default_tier.as_deref() == Some("priority");
        let default_label = default_tier
            .as_deref()
            .map(app_mod::service_tier_display_label)
            .unwrap_or("Standard");
        app.push_display_message(DisplayMessage::system(app_mod::fast_mode_overview_message(
            enabled,
            current_label,
            default_enabled,
            default_label,
        )));
        return Ok(true);
    }

    if let Some(mode) = trimmed.strip_prefix("/fast ") {
        let mode = mode.trim().to_ascii_lowercase();
        let service_tier = match mode.as_str() {
            "on" => "priority",
            "ultra" | "ultrafast" => "ultrafast",
            "off" => "off",
            "status" => {
                let current = app.remote_service_tier.as_deref();
                let enabled = app_mod::service_tier_is_fast(current);
                let current_label = current
                    .map(app_mod::service_tier_display_label)
                    .unwrap_or("Standard");
                let default_tier = crate::config::Config::load().provider.openai_service_tier;
                let default_enabled = default_tier.as_deref() == Some("priority");
                let default_label = default_tier
                    .as_deref()
                    .map(app_mod::service_tier_display_label)
                    .unwrap_or("Standard");
                app.push_display_message(DisplayMessage::system(
                    app_mod::fast_mode_overview_message(
                        enabled,
                        current_label,
                        default_enabled,
                        default_label,
                    ),
                ));
                return Ok(true);
            }
            _ => {
                app.push_display_message(DisplayMessage::error(
                    "Usage: /fast [on|ultra|off|status|default ...]",
                ));
                return Ok(true);
            }
        };
        request_remote_service_tier(app, remote, service_tier).await?;
        return Ok(true);
    }

    if trimmed == "/transport" {
        let current = app.remote_transport.as_deref().unwrap_or("unknown");
        let transports = ["auto", "https", "websocket"];
        let list: Vec<String> = transports
            .iter()
            .map(|t| {
                if Some(*t) == app.remote_transport.as_deref() {
                    format!("{} <- current", t)
                } else {
                    t.to_string()
                }
            })
            .collect();
        app.push_display_message(DisplayMessage::system(format!(
            "Transport: {}\nAvailable: {}\nUse /transport <mode> to change.",
            current,
            list.join(" · ")
        )));
        return Ok(true);
    }

    if let Some(mode) = trimmed.strip_prefix("/transport ") {
        let mode = mode.trim();
        if mode.is_empty() {
            app.push_display_message(DisplayMessage::error("Usage: /transport <mode>"));
            return Ok(true);
        }
        remote.set_transport(mode).await?;
        return Ok(true);
    }

    if crate::tui::app::auth::handle_account_command_remote(app, trimmed, remote).await? {
        return Ok(true);
    }

    Ok(false)
}
