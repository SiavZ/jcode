// Purpose: Dispatch plugin, skills, tasks, identity, version, cache and context commands.
// Invariants: Apply the SSH restriction before local plugin actions and return false for unrelated input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-base/src/config/config_preferences.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_cache_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_context_report.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin.rs
// ├── crates/jcode-tui/src/tui/plugin_command.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: chrono [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/identity.rs
// └── crates/jcode-tui/src/tui/app/tests/skills_and_mcp.rs
use super::*;

pub(in crate::tui::app) fn handle_info_command(app: &mut App, trimmed: &str) -> bool {
    if let Some(command) = crate::tui::plugin_command::parse(trimmed) {
        if super::super::commands_dispatch::ssh_local_action_blocked(app, "Plugin management") {
            return true;
        }
        match command {
            Ok(command) => {
                let directory = app
                    .session
                    .working_dir
                    .as_deref()
                    .map(std::path::PathBuf::from)
                    .or_else(|| std::env::current_dir().ok());
                match directory {
                    Some(directory) => {
                        app.dialog = Some(crate::tui::dialog::Dialog::plugins(directory, command));
                    }
                    None => app.push_display_message(DisplayMessage::error(
                        "Cannot determine the plugin project directory".to_string(),
                    )),
                }
            }
            Err(error) => app.push_display_message(DisplayMessage::error(error)),
        }
        return true;
    }
    if trimmed == "/skills" {
        app.open_skills_dialog();
        return true;
    }
    if trimmed == "/tasks" {
        app.open_tasks_dialog();
        return true;
    }

    if handle_skills_or_mcp_info_command(app, trimmed) {
        return true;
    }

    if trimmed == "/id" {
        use crate::tui::TuiState;

        let client_name = TuiState::session_display_name(app)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unnamed".to_string());
        let session_id = TuiState::current_session_id(app)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".to_string());
        let server_name = if app.is_remote {
            TuiState::server_display_name(app).unwrap_or_else(|| "connected server".to_string())
        } else {
            "local (in-process)".to_string()
        };
        let mode = if crate::tui::is_ssh_remote() {
            "ssh-remote"
        } else if app.is_remote {
            "remote/shared-server"
        } else {
            "local/in-process"
        };
        let client_version = jcode_build_meta::version();

        let mut clipboard_text = format!(
            "client: {client_name}\nsession_id: {session_id}\nserver: {server_name}\nmode: {mode}\nclient_version: {client_version}"
        );
        if app.is_remote
            && let Some(server_version) = app.remote_server_version.as_deref()
        {
            clipboard_text.push_str(&format!("\nserver_version: {server_version}"));
        }

        let copied = super::super::helpers::copy_to_clipboard(&clipboard_text);
        let content = if copied {
            format!("{clipboard_text}\n(copied to clipboard)")
        } else {
            clipboard_text
        };

        app.push_display_message(DisplayMessage::system(content).with_title("Identity"));
        app.set_status_notice(if copied {
            "Copied ID info to clipboard"
        } else {
            "Session ID info"
        });
        return true;
    }

    if trimmed == "/version" {
        let version = jcode_build_meta::version();
        let is_canary = if app.session.is_canary {
            " (canary/self-dev)"
        } else {
            ""
        };
        let mut content = format!("jcode client: {}{}", version, is_canary);
        if app.is_remote {
            content.push_str("\nmode: remote/shared-server");
            let server_label = match (&app.remote_server_icon, &app.remote_server_short_name) {
                (Some(icon), Some(name)) => format!("{} {}", icon, name),
                (None, Some(name)) => name.clone(),
                _ => "connected server".to_string(),
            };
            content.push_str(&format!("\nserver: {}", server_label));
            content.push_str(&format!(
                "\nserver version: {}",
                app.remote_server_version
                    .as_deref()
                    .unwrap_or("unknown until history sync")
            ));
            if app.remote_server_has_update.unwrap_or(false) {
                content.push_str(
                    "\nstatus: server is older or differs from installed stable/current; reload recommended",
                );
            } else {
                content.push_str(
                    "\nstatus: server matches installed channel or no newer binary is known",
                );
            }
        } else {
            content.push_str("\nmode: local/in-process");
        }
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content,
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        return true;
    }

    if trimmed == "/changelog" {
        app.changelog_scroll = Some(0);
        app.set_status_notice("Changelog");
        return true;
    }

    if trimmed == "/cache" || trimmed.starts_with("/cache ") {
        let arg = trimmed.strip_prefix("/cache").unwrap_or("").trim();
        match arg {
            "" | "stats" | "status" => {
                app.push_display_message(DisplayMessage {
                    role: "usage".to_string(),
                    content: cache_stats::format_cache_stats(app),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: Some("KV cache stats".to_string()),
                    tool_data: None,
                });
                app.set_status_notice("Cache stats");
            }
            "extend" | "1h" | "1hour" | "extended" | "5m" | "5min" | "default" | "reset" => {
                let enabled = !matches!(arg, "5m" | "5min" | "default" | "reset");
                match crate::config::Config::set_anthropic_cache_ttl_1h(enabled) {
                    Ok(()) => {
                        let message = if enabled {
                            "Saved Anthropic cache TTL: 1 hour, including future sessions. Cache writes cost 2x base input tokens.\nApplies to subsequent requests, not already-written cache entries. Use /cache 5m to revert."
                        } else {
                            "Saved Anthropic cache TTL: 5 minutes, including future sessions. Applies to subsequent requests. Use /cache extend for 1 hour."
                        };
                        app.push_display_message(DisplayMessage::system(format!(
                            "{message}\nOpenAI cache retention is provider/model-managed and is not changed by this setting."
                        )));
                    }
                    Err(error) => app.push_display_message(DisplayMessage::error(format!(
                        "Could not save cache preference: {error}"
                    ))),
                }
            }
            _ => {
                app.push_display_message(DisplayMessage::error(
                    "Usage: /cache or /cache stats (report), /cache extend (save Anthropic 1 hour), /cache 5m (save Anthropic 5 minutes)"
                        .to_string(),
                ));
            }
        }
        return true;
    }

    if trimmed == "/info" {
        let version = jcode_build_meta::version();
        let terminal_size = crossterm::terminal::size()
            .map(|(w, h)| format!("{}x{}", w, h))
            .unwrap_or_else(|_| "unknown".to_string());
        let cwd = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "unknown".to_string());

        let turn_count = app
            .display_messages
            .iter()
            .filter(|m| m.role == "user")
            .count();

        let session_duration = chrono::Utc::now().signed_duration_since(app.session.created_at);
        let duration_str = if app.is_remote
            && (crate::tui::is_ssh_remote()
                || app.active_client_session_id() != Some(app.session.id.as_str()))
        {
            "unavailable".to_string()
        } else if session_duration.num_hours() > 0 {
            format!(
                "{}h {}m",
                session_duration.num_hours(),
                session_duration.num_minutes() % 60
            )
        } else if session_duration.num_minutes() > 0 {
            format!("{}m", session_duration.num_minutes())
        } else {
            format!("{}s", session_duration.num_seconds())
        };

        let mut info = String::new();
        info.push_str(&format!("Version: {}\n", version));
        info.push_str(&format!(
            "Session: {} ({})\n",
            app.session_display_name().as_deref().unwrap_or("unnamed"),
            app.active_client_session_id().unwrap_or("unknown")
        ));
        info.push_str(&format!(
            "Duration: {} ({} turns)\n",
            duration_str, turn_count
        ));
        if app.session_tokens_partial() {
            info.push_str("Tokens: partial usage\n");
        } else if app.display_token_totals().is_some() {
            // Upstream's checked totals: the fork's history+live sum plus cache-inclusive prompts.
            let (prompt, output) = app.observed_session_tokens();
            info.push_str(&format!("Tokens: ↑{prompt} ↓{output}\n"));
        } else {
            info.push_str("Tokens: unavailable\n");
        }
        info.push_str(&format!("Terminal: {}\n", terminal_size));
        info.push_str(&format!("CWD: {}\n", cwd));
        info.push_str(&format!(
            "Features: memory={}, swarm={}\n",
            if app.memory_enabled { "on" } else { "off" },
            if app.swarm_enabled { "on" } else { "off" }
        ));

        if let Some(ref model) = app.remote_provider_model {
            info.push_str(&format!("Model: {}\n", model));
        }
        if let Some(ref provider_id) = app.provider_session_id {
            info.push_str(&format!(
                "Provider Session: {}...\n",
                jcode_core::util::truncate_str(provider_id, 16)
            ));
        }

        if app.session.is_canary {
            info.push_str("\nSelf-Dev Mode: enabled\n");
            if let Some(ref build) = app.session.testing_build {
                info.push_str(&format!("Testing Build: {}\n", build));
            }
        }

        if app.is_remote {
            info.push_str("\nRemote Mode: connected\n");
            if let Some(count) = app.remote_client_count {
                info.push_str(&format!("Connected Clients: {}\n", count));
            }
        }

        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: info,
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        return true;
    }

    if trimmed == "/context" {
        context_report::show_context(app);
        return true;
    }

    false
}
