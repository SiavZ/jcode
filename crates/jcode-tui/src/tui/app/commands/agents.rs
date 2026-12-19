// Purpose: Handle /swarm-prompt editing and /agents model picker routing for swarm, review, judge, memory and ambient agents.
// Invariants: The project swarm prompt wins over the global one and the default prompt is written only when neither file has content.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/agents.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: std [runtime]
use super::*;

fn parse_agents_target(raw: &str) -> Option<crate::tui::AgentModelTarget> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "swarm" | "agent" | "agents" | "subagent" | "subagents" => {
            Some(crate::tui::AgentModelTarget::Swarm)
        }
        "review" | "reviewer" | "code-review" | "codereview" => {
            Some(crate::tui::AgentModelTarget::Review)
        }
        "judge" | "judging" | "execution-judge" | "autojudge" => {
            Some(crate::tui::AgentModelTarget::Judge)
        }
        "memory" | "memories" | "sidecar" => Some(crate::tui::AgentModelTarget::Memory),
        "ambient" => Some(crate::tui::AgentModelTarget::Ambient),
        _ => None,
    }
}

fn file_has_nonblank_content(path: &std::path::Path) -> bool {
    std::fs::read_to_string(path)
        .map(|content| !content.trim().is_empty())
        .unwrap_or(false)
}

pub(super) fn ensure_swarm_prompt_edit_path(
    working_dir: Option<&str>,
    jcode_dir: &std::path::Path,
) -> std::io::Result<PathBuf> {
    let project_dir = match working_dir {
        Some(path) => PathBuf::from(path),
        None => std::env::current_dir()?,
    };
    let project_path = project_dir.join(".jcode").join("swarm-prompt.md");
    if file_has_nonblank_content(&project_path) {
        return Ok(project_path);
    }

    let global_path = jcode_dir.join("swarm-prompt.md");
    if file_has_nonblank_content(&global_path) {
        return Ok(global_path);
    }

    std::fs::create_dir_all(jcode_dir)?;
    let contents = format!("{}\n", crate::prompt::DEFAULT_SWARM_PROMPT.trim());
    std::fs::write(&global_path, contents)?;
    Ok(global_path)
}

pub(in crate::tui::app) fn handle_swarm_prompt_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed != "/swarm-prompt"
        && trimmed != "/swarm-prompt edit"
        && trimmed != "/swarm-prompt open"
    {
        if trimmed.starts_with("/swarm-prompt ") {
            app.push_display_message(DisplayMessage::error("Usage: /swarm-prompt".to_string()));
            return true;
        }
        return false;
    }

    let jcode_dir = match crate::storage::jcode_dir() {
        Ok(path) => path,
        Err(error) => {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to locate the Jcode config directory: {}",
                error
            )));
            return true;
        }
    };
    let path = match ensure_swarm_prompt_edit_path(app.session.working_dir.as_deref(), &jcode_dir) {
        Ok(path) => path,
        Err(error) => {
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to prepare the swarm prompt file: {}",
                error
            )));
            return true;
        }
    };

    let editor = jcode_env::var("VISUAL")
        .or_else(|_| jcode_env::var("EDITOR"))
        .unwrap_or_else(|_| "nano".to_string());
    let mut parts = editor.split_whitespace();
    let Some(bin) = parts.next() else {
        app.push_display_message(DisplayMessage::error(
            "$VISUAL/$EDITOR is empty; cannot open the swarm prompt.".to_string(),
        ));
        return true;
    };
    let extra: Vec<&str> = parts.collect();
    let mut command = jcode_env::command(bin);
    command.args(&extra).arg(&path);
    match run_interactive_editor(&mut command) {
        Ok(status) if status.success() => {
            app.push_display_message(DisplayMessage::system(format!(
                "Edited the active swarm routing prompt in {}:\n{}\n\nNew agents will use this prompt immediately. Existing agents retain their current prompt to preserve their context cache.",
                editor,
                path.display()
            )));
            app.set_status_notice("Edited swarm prompt");
        }
        Ok(status) => app.push_display_message(DisplayMessage::error(format!(
            "Editor '{}' exited with status {} while editing {}",
            editor,
            status,
            path.display()
        ))),
        Err(error) => app.push_display_message(DisplayMessage::error(format!(
            "Failed to launch editor '{}' for {}: {}",
            editor,
            path.display(),
            error
        ))),
    }
    true
}

pub(in crate::tui::app) fn handle_agents_command(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/agents") {
        return false;
    }

    let rest = trimmed.strip_prefix("/agents").unwrap_or("").trim();
    let (global, rest) = match rest.split_once(' ') {
        Some(("global" | "default", tail)) => (true, tail.trim()),
        _ if matches!(rest, "global" | "default") => (true, ""),
        _ => (false, rest),
    };
    app.agent_models_global_scope = global;
    if rest.is_empty() {
        app.open_agents_picker();
        return true;
    }

    let Some(target) = parse_agents_target(rest) else {
        app.push_display_message(DisplayMessage::error(
            "Usage: /agents [default|global] [swarm|review|judge|memory|ambient]".to_string(),
        ));
        return true;
    };

    app.open_agent_model_picker(target);
    true
}
