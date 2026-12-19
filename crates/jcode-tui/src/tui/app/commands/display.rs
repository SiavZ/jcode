// Purpose: Handle /alignment, /thinking-display, /compact-notifications, /show-agentgrep-output, /tool-call-details and /latex display settings.
// Invariants: Each setting applies to the session first and a failed config save is reported without reverting the session change.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/display.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/shortcut_hints.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/app/state_ui_panels.rs
use super::*;

fn alignment_label(centered: bool) -> &'static str {
    if centered { "centered" } else { "left-aligned" }
}

fn alignment_status_notice(centered: bool) -> &'static str {
    if centered {
        "Layout: Centered"
    } else {
        "Layout: Left-aligned"
    }
}

fn parse_alignment_value(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "centered" | "center" | "centre" | "on" => Some(true),
        "left" | "left-aligned" | "left_aligned" | "off" => Some(false),
        _ => None,
    }
}

fn parse_on_off_value(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" | "compact" | "true" | "1" | "yes" | "enable" | "enabled" => Some(true),
        "off" | "full" | "false" | "0" | "no" | "disable" | "disabled" => Some(false),
        _ => None,
    }
}

fn handle_compact_notifications_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/compact-notifications" && !trimmed.starts_with("/compact-notifications ") {
        return false;
    }

    let rest = trimmed
        .strip_prefix("/compact-notifications")
        .unwrap_or("")
        .trim();

    if rest.is_empty() || matches!(rest, "show" | "status") {
        let current = crate::config::config().display.compact_notifications;
        app.push_display_message(DisplayMessage::system(format!(
            "Compact notifications are currently {}.\n\nWhen on, swarm/file-activity notifications collapse to a single line (path · summary) instead of the full multi-line card with diff preview.\n\nUse /compact-notifications on or /compact-notifications off to change it.",
            if current { "on" } else { "off" }
        )));
        return true;
    }

    let Some(enabled) = parse_on_off_value(rest) else {
        app.push_display_message(DisplayMessage::error(
            "Usage: /compact-notifications (show), /compact-notifications on, or /compact-notifications off".to_string(),
        ));
        return true;
    };

    app.set_status_notice(format!(
        "Compact notifications: {}",
        if enabled { "on" } else { "off" }
    ));
    match crate::config::Config::set_compact_notifications(enabled) {
        Ok(()) => app.push_display_message(DisplayMessage::system(format!(
            "Saved compact notifications: {}. Applied to this session immediately.",
            if enabled { "on" } else { "off" }
        ))),
        Err(error) => app.push_display_message(DisplayMessage::error(format!(
            "Applied compact notifications {} for this session, but failed to save it as the default: {}",
            if enabled { "on" } else { "off" },
            error
        ))),
    }

    true
}

fn handle_tool_call_details_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/tool-call-details" && !trimmed.starts_with("/tool-call-details ") {
        return false;
    }

    let rest = trimmed
        .strip_prefix("/tool-call-details")
        .unwrap_or("")
        .trim();

    if rest.is_empty() || matches!(rest, "show" | "status") {
        let current = crate::config::config().display.tool_call_details;
        app.push_display_message(DisplayMessage::system(format!(
            "Tool call details are currently {}.\n\nWhen on, tool rows show the dimmed technical detail (command, path, args) next to the model-provided intent. When off, rows with an intent show only the intent; rows without an intent still show the technical detail.\n\nUse /tool-call-details on or /tool-call-details off to change it.",
            if current { "on" } else { "off" }
        )));
        return true;
    }

    let Some(enabled) = parse_on_off_value(rest) else {
        app.push_display_message(DisplayMessage::error(
            "Usage: /tool-call-details (show), /tool-call-details on, or /tool-call-details off"
                .to_string(),
        ));
        return true;
    };

    app.set_status_notice(format!(
        "Tool call details: {}",
        if enabled { "on" } else { "off" }
    ));
    match crate::config::Config::set_tool_call_details(enabled) {
        Ok(()) => app.push_display_message(DisplayMessage::system(format!(
            "Saved tool call details: {}. Applied to this session immediately.",
            if enabled { "on" } else { "off" }
        ))),
        Err(error) => app.push_display_message(DisplayMessage::error(format!(
            "Applied tool call details {} for this session, but failed to save it as the default: {}",
            if enabled { "on" } else { "off" },
            error
        ))),
    }

    true
}

fn handle_show_agentgrep_output_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/show-agentgrep-output" && !trimmed.starts_with("/show-agentgrep-output ") {
        return false;
    }

    let rest = trimmed
        .strip_prefix("/show-agentgrep-output")
        .unwrap_or("")
        .trim();

    if rest.is_empty() || matches!(rest, "show" | "status") {
        let current = crate::config::config().display.show_agentgrep_output;
        app.push_display_message(DisplayMessage::system(format!(
            "Show agentgrep output is currently {}.\n\nWhen on, the full agentgrep search results render inline in the transcript instead of just the one-line summary.\n\nUse /show-agentgrep-output on or /show-agentgrep-output off to change it.",
            if current { "on" } else { "off" }
        )));
        return true;
    }

    let Some(enabled) = parse_on_off_value(rest) else {
        app.push_display_message(DisplayMessage::error(
            "Usage: /show-agentgrep-output (show), /show-agentgrep-output on, or /show-agentgrep-output off".to_string(),
        ));
        return true;
    };

    app.set_status_notice(format!(
        "Show agentgrep output: {}",
        if enabled { "on" } else { "off" }
    ));
    match crate::config::Config::set_show_agentgrep_output(enabled) {
        Ok(()) => app.push_display_message(DisplayMessage::system(format!(
            "Saved show agentgrep output: {}. Applied to this session immediately.",
            if enabled { "on" } else { "off" }
        ))),
        Err(error) => app.push_display_message(DisplayMessage::error(format!(
            "Applied show agentgrep output {} for this session, but failed to save it as the default: {}",
            if enabled { "on" } else { "off" },
            error
        ))),
    }

    true
}

pub(in crate::tui::app) fn handle_latex_command(app: &mut App, trimmed: &str) -> bool {
    let Some(rest) = slash_command_rest(trimmed, "/latex") else {
        return false;
    };
    let arg = rest.trim();

    let current = crate::config::config().display.latex_rendering;
    if arg.is_empty() || arg.eq_ignore_ascii_case("status") {
        app.push_display_message(DisplayMessage::system(format!(
            "LaTeX rendering: {} (use /latex [on|off|none|unicode|image|status])\n\n  none    - keep raw $...$ source\n  unicode - terminal-friendly text math\n  image   - typeset PNG per formula (needs latex+dvipng or pdflatex+pdftocairo)",
            current.as_str()
        )));
        return true;
    }

    let mode = match arg.to_ascii_lowercase().as_str() {
        "on" => Some(crate::config::LatexRenderingMode::Image),
        "off" => Some(crate::config::LatexRenderingMode::Unicode),
        _ => crate::config::LatexRenderingMode::parse(arg),
    };
    let Some(mode) = mode else {
        app.push_display_message(DisplayMessage::error(
            "Usage: /latex [on|off|none|unicode|image|status]".to_string(),
        ));
        return true;
    };

    match crate::config::Config::set_latex_rendering(mode) {
        Ok(()) => {
            let effective = crate::config::config().display.latex_rendering;
            app.set_status_notice(format!("LaTeX rendering: {}", effective.as_str()));
            let override_note = if effective != mode {
                " JCODE_LATEX_RENDERING overrides the saved mode."
            } else {
                ""
            };
            app.push_display_message(DisplayMessage::system(format!(
                "Saved LaTeX rendering: {}. Effective mode: {}.{}",
                mode.as_str(),
                effective.as_str(),
                override_note
            )))
        }
        Err(error) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to set LaTeX rendering to {}: {}. Nothing changed; the session keeps {}.",
            mode.as_str(),
            error,
            crate::config::config().display.latex_rendering.as_str()
        ))),
    }
    true
}

fn handle_alignment_command(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/alignment") {
        return false;
    }

    let rest = trimmed.strip_prefix("/alignment").unwrap_or("").trim();

    if rest.is_empty() || matches!(rest, "show" | "status") {
        let saved = crate::config::Config::load().display.centered;
        app.push_display_message(DisplayMessage::system(format!(
            "Alignment is currently {}.\nSaved default: {}.\n\nUse /alignment centered or /alignment left to change it permanently, or press {} to toggle it for the current session.",
            alignment_label(app.centered),
            alignment_label(saved), jcode_tui_core::keybind::alt_chord("C")
        )));
        return true;
    }

    let Some(centered) = parse_alignment_value(rest) else {
        app.push_display_message(DisplayMessage::error(
            "Usage: /alignment (show), /alignment centered, or /alignment left".to_string(),
        ));
        return true;
    };

    app.set_centered(centered);
    app.set_status_notice(alignment_status_notice(centered));
    app.record_keybinding_slow(super::super::shortcut_hints::LearnableAction::Alignment);

    match crate::config::Config::set_display_centered(centered) {
        Ok(()) => app.push_display_message(DisplayMessage::system(format!(
            "Saved default alignment: {}. Applied to this session immediately.",
            alignment_label(centered)
        ))),
        Err(error) => app.push_display_message(DisplayMessage::error(format!(
            "Applied {} alignment for this session, but failed to save it as the default: {}",
            alignment_label(centered),
            error
        ))),
    }

    true
}

fn handle_reasoning_display_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/reasoning"
        && !trimmed.starts_with("/reasoning ")
        && trimmed != "/thinking"
        && !trimmed.starts_with("/thinking ")
        && trimmed != "/thinking-display"
        && !trimmed.starts_with("/thinking-display ")
    {
        return false;
    }

    let rest = trimmed
        .strip_prefix("/thinking-display")
        .or_else(|| trimmed.strip_prefix("/reasoning"))
        .or_else(|| trimmed.strip_prefix("/thinking"))
        .unwrap_or("")
        .trim();

    if rest.is_empty() || matches!(rest, "show" | "status") {
        let current = crate::config::config().display.reasoning_display();
        app.push_display_message(DisplayMessage::system(format!(
            "Thinking display is currently {}.\n\n\
             Modes:\n\
             • off - never show thinking text\n\
             • full - keep every thinking trace in the transcript\n\
             • current - show only the current turn's thinking (anchored in place while reading, cleared on the next prompt and omitted on reload)\n\n\
             Use /thinking-display <off|full|current> to change it. To change how hard the model thinks, use /effort.",
            current.label()
        )));
        return true;
    }

    let Some(mode) = crate::config::ReasoningDisplayMode::parse(rest) else {
        app.push_display_message(DisplayMessage::error(
            "Usage: /thinking-display (show), then off, full, or current".to_string(),
        ));
        return true;
    };

    app.set_status_notice(format!("Thinking display: {}", mode.label()));
    let save_result = crate::config::Config::set_reasoning_display(mode);
    app.apply_reasoning_display_mode_immediately(mode);
    match save_result {
        Ok(()) => app.push_display_message(DisplayMessage::system(format!(
            "Saved thinking display: {}. Applied to this session immediately.",
            mode.label()
        ))),
        Err(error) => app.push_display_message(DisplayMessage::error(format!(
            "Applied thinking display {} for this session, but failed to save it as the default: {}",
            mode.label(),
            error
        ))),
    }

    true
}

pub(in crate::tui::app) fn handle_display_settings_command(app: &mut App, trimmed: &str) -> bool {
    handle_alignment_command(app, trimmed)
        || handle_reasoning_display_command(app, trimmed)
        || handle_compact_notifications_command(app, trimmed)
        || handle_show_agentgrep_output_command(app, trimmed)
        || handle_tool_call_details_command(app, trimmed)
}
