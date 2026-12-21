// Purpose: Handle /voice, /dictate, /config, /usage, /subscription, /fix and /telemetry, and chain display, swarm prompt, agent and compact commands.
// Invariants: Telemetry changes go through set_category_settings with all six categories, and /config edit creates the default file before opening the editor.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/settings.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_subscription_status.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands/agents.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands/display.rs
// ├── crates/jcode-tui/src/tui/app/commands_compact.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dictation.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/app/voice_input.rs
use super::*;

pub(in crate::tui::app) fn handle_dictation_command(app: &mut App, trimmed: &str) -> bool {
    if app.handle_jarvis_command(trimmed, None) {
        return true;
    }
    if let Some(rest) = slash_command_rest(trimmed, "/voice history") {
        let notice = app.jarvis_listener.queue_history(rest);
        app.set_status_notice(notice);
        return true;
    }
    if trimmed == "/voice" {
        app.toggle_voice_input();
        return true;
    }
    if trimmed.starts_with("/voice ") {
        let key = app.voice_input_key_label().unwrap_or("unbound").to_string();
        app.push_display_message(DisplayMessage::error(format!(
            "Usage: /voice (or {key}) starts recording, run it again to send, Esc cancels.\n\
             Needs a Nari API key (NARI_API_KEY or ~/.config/jcode/nari.env)."
        )));
        return true;
    }
    if trimmed == "/dictate" || trimmed == "/dictation" {
        app.handle_dictation_trigger();
        return true;
    }

    if trimmed.starts_with("/dictate ") || trimmed.starts_with("/dictation ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: /dictate\nConfigure [dictation] in ~/.jcode/config.toml to customize command, mode, hotkey, and timeout."
                .to_string(),
        ));
        return true;
    }

    false
}

pub(in crate::tui::app) fn handle_config_command(app: &mut App, trimmed: &str) -> bool {
    if handle_display_settings_command(app, trimmed) {
        return true;
    }

    if handle_swarm_prompt_command(app, trimmed) {
        return true;
    }

    if handle_agents_command(app, trimmed) {
        return true;
    }

    if handle_compact_command(app, trimmed) {
        return true;
    }

    if trimmed == "/fix" {
        app.run_fix_command();
        return true;
    }

    if handle_usage_command(app, trimmed) {
        return true;
    }

    if trimmed == "/subscription" || trimmed == "/subscription status" {
        app.show_jcode_subscription_status();
        return true;
    }

    if trimmed == "/config" {
        use crate::config::config;
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: config().display_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        return true;
    }

    if trimmed == "/config init" || trimmed == "/config create" {
        use crate::config::Config;
        match Config::create_default_config_file() {
            Ok(path) => {
                app.push_display_message(DisplayMessage {
                    role: "system".to_string(),
                    content: format!(
                        "Created default config file at:\n{}\n\nEdit this file to customize your keybindings and settings.",
                        path.display()
                    ),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
            }
            Err(e) => {
                app.push_display_message(DisplayMessage {
                    role: "system".to_string(),
                    content: format!("Failed to create config file: {}", e),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
            }
        }
        return true;
    }

    if trimmed == "/config edit" {
        use crate::config::Config;
        if let Some(path) = Config::path() {
            if !path.exists()
                && let Err(e) = Config::create_default_config_file()
            {
                app.push_display_message(DisplayMessage {
                    role: "system".to_string(),
                    content: format!("Failed to create config file: {}", e),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
                return true;
            }

            let editor = jcode_env::var("EDITOR").unwrap_or_else(|_| "nano".to_string());
            // $EDITOR may contain arguments (e.g. "zed --wait" or "code -w"), so
            // split on whitespace and use the first token as the binary, passing
            // the rest as leading args before the file path. Report spawn errors
            // instead of swallowing them so the user is not left confused.
            let mut parts = editor.split_whitespace();
            match parts.next() {
                Some(bin) => {
                    let extra: Vec<&str> = parts.collect();
                    let mut command = jcode_env::command(bin);
                    command.args(&extra).arg(&path);
                    match run_interactive_editor(&mut command) {
                        Ok(status) if status.success() => {
                            app.push_display_message(DisplayMessage::system(format!(
                                "Edited config in {}:\n{}\n\n*Restart jcode after editing for changes to take effect.*",
                                editor,
                                path.display()
                            )));
                            app.set_status_notice("Edited config");
                        }
                        Ok(status) => app.push_display_message(DisplayMessage::error(format!(
                            "Editor '{}' exited with status {}",
                            editor, status
                        ))),
                        Err(e) => app.push_display_message(DisplayMessage::error(format!(
                            "Failed to launch editor '{}': {}",
                            editor, e
                        ))),
                    }
                }
                None => {
                    app.push_display_message(DisplayMessage::error(
                        "$EDITOR is set to an empty value; cannot open config.".to_string(),
                    ));
                }
            }
        }
        return true;
    }

    if trimmed.starts_with("/config ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: /config (show), /config init (create), /config edit (open in editor)"
                .to_string(),
        ));
        return true;
    }

    false
}

pub(in crate::tui::app) fn handle_usage_command(app: &mut App, trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix("/usage") else {
        return false;
    };

    if !rest.is_empty()
        && !rest
            .chars()
            .next()
            .map(|c| c.is_whitespace())
            .unwrap_or(false)
    {
        return false;
    }

    let filter = rest.trim();
    app.usage_provider_filter = (!filter.is_empty()).then(|| filter.to_string());
    app.open_usage_inline_loading();
    app.request_usage_report();
    true
}

fn telemetry_status_label(checked: [bool; 6]) -> String {
    match checked.iter().filter(|&&on| on).count() {
        0 => "Telemetry: off".to_string(),
        on if on == checked.len() => "Telemetry: sharing everything, thank you".to_string(),
        on => format!("Telemetry: {on} of {} categories on", checked.len()),
    }
}

/// `/telemetry [all|none|<category> on|off]` shows or changes telemetry preferences.
pub(in crate::tui::app) fn handle_telemetry_command(app: &mut App, trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix("/telemetry") else {
        return false;
    };
    if !rest.is_empty()
        && !rest
            .chars()
            .next()
            .map(|c| c.is_whitespace())
            .unwrap_or(false)
    {
        return false;
    }

    use crate::telemetry::TelemetryCategory;
    let args: Vec<String> = rest
        .split_whitespace()
        .map(|a| a.to_ascii_lowercase())
        .collect();
    let mut checked = crate::telemetry::category_settings();
    let parse_on = |v: &str| match v {
        "on" | "yes" | "true" | "1" => Some(true),
        "off" | "no" | "false" | "0" => Some(false),
        _ => None,
    };
    let usage = "Usage: /telemetry [all|none] or /telemetry <category> on|off. Categories: content, usage, crashes, features, cost, accounts.";
    match args.as_slice() {
        [] => {
            let mut text = String::from("Telemetry settings:\n");
            for (i, category) in TelemetryCategory::ALL.into_iter().enumerate() {
                text.push_str(&format!(
                    "  [{}] {} ({}): {}\n",
                    if checked[i] { "x" } else { " " },
                    category.label(),
                    category.key(),
                    category.caption()
                ));
            }
            if crate::telemetry::opt_out_forced_by_env() {
                text.push_str("Your environment disables all telemetry (JCODE_NO_TELEMETRY / DO_NOT_TRACK).\n");
            }
            text.push_str(usage);
            app.push_display_message(DisplayMessage::system(text));
            app.set_status_notice(telemetry_status_label(checked));
            return true;
        }
        [all] if matches!(all.as_str(), "all" | "everything" | "on") => checked = [true; 6],
        [none] if matches!(none.as_str(), "none" | "nothing" | "off") => checked = [false; 6],
        [all, value] if all == "all" && parse_on(value).is_some() => {
            checked = [parse_on(value).unwrap_or(false); 6]
        }
        [key, value] => match (TelemetryCategory::from_key(key), parse_on(value)) {
            (Some(category), Some(on)) => {
                if let Some(i) = TelemetryCategory::ALL.iter().position(|c| *c == category) {
                    checked[i] = on;
                }
            }
            _ => {
                app.push_display_message(DisplayMessage::error(usage.to_string()));
                return true;
            }
        },
        _ => {
            app.push_display_message(DisplayMessage::error(usage.to_string()));
            return true;
        }
    }
    crate::telemetry::set_category_settings(checked);
    let label = telemetry_status_label(checked);
    app.push_display_message(DisplayMessage::system(label.clone()));
    app.set_status_notice(label);
    true
}
