// Purpose: Build the transient split view transcript and status text.
// Invariants: Retain prompt grouping and include in-progress output without modifying chat history.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/split_view/command.rs
// ├── crates/jcode-tui/src/tui/app/split_view/panel.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/split_view/command.rs
// ├── crates/jcode-tui/src/tui/app/split_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/panel_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/reload_input_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
use super::App;
use crate::side_panel::{
    SidePanelPage, SidePanelPageFormat, SidePanelPageSource, SidePanelSnapshot,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

pub(super) const SPLIT_VIEW_PAGE_ID: &str = "split_view";
const SPLIT_VIEW_TITLE: &str = "Split View";

mod command;
mod panel;
pub(super) use command::handle_split_view_command;

pub(super) fn split_view_status_message(app: &App) -> String {
    format!(
        "Split view: {}\n\nWhen enabled, the side panel mirrors the current chat so you can scroll older context there while keeping the main composer and live output in view. It is transient and not persisted to session side-panel storage.",
        if app.split_view_enabled {
            "enabled"
        } else {
            "disabled"
        }
    )
}

fn build_split_view_markdown(app: &App) -> String {
    if app.display_messages.is_empty() && app.streaming.streaming_text.trim().is_empty() {
        return split_view_placeholder_markdown();
    }

    let mut markdown = String::from(
        "# Split View\n\nMirror of the current chat. Scroll here independently while keeping the composer active in the main pane.\n\nTips:\n- `Ctrl+L` focuses the side pane\n- `Ctrl+H` returns focus to the main chat\n- `j/k`, `PageUp/PageDown`, and `g/G` scroll the side pane\n",
    );

    let mut prompt_number = 0usize;
    let mut assistant_after_prompt = 0usize;

    for message in &app.display_messages {
        markdown.push_str("\n---\n\n");
        match message.role.as_str() {
            "user" => {
                prompt_number += 1;
                assistant_after_prompt = 0;
                markdown.push_str(&format!("## Prompt {}\n\n", prompt_number));
                push_markdown_body(&mut markdown, &message.content);
            }
            "assistant" => {
                assistant_after_prompt += 1;
                if prompt_number > 0 {
                    if assistant_after_prompt == 1 {
                        markdown.push_str(&format!("## Response {}\n\n", prompt_number));
                    } else {
                        markdown.push_str(&format!(
                            "## Response {}.{}\n\n",
                            prompt_number, assistant_after_prompt
                        ));
                    }
                } else {
                    markdown.push_str("## Assistant\n\n");
                }
                push_markdown_body(&mut markdown, &message.content);
            }
            "tool" => {
                let title = message
                    .title
                    .as_deref()
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or("Tool");
                markdown.push_str(&format!("## {}\n\n", title));
                if let Some(tool) = message.tool_data.as_ref() {
                    markdown.push_str(&format!("- Tool: `{}`\n\n", tool.name));
                }
                markdown.push_str(&fenced_block(
                    "text",
                    if message.content.trim().is_empty() {
                        "(empty)"
                    } else {
                        message.content.as_str()
                    },
                ));
                markdown.push('\n');
            }
            "system" => {
                let title = message
                    .title
                    .as_deref()
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or("System");
                markdown.push_str(&format!("## {}\n\n", title));
                markdown.push_str(&fenced_block(
                    "text",
                    if message.content.trim().is_empty() {
                        "(empty)"
                    } else {
                        message.content.as_str()
                    },
                ));
                markdown.push('\n');
            }
            other => {
                markdown.push_str(&format!("## {}\n\n", capitalize_role(other)));
                push_markdown_body(&mut markdown, &message.content);
            }
        }
    }

    let streaming_text = app.streaming.streaming_text.trim();
    if !streaming_text.is_empty() {
        markdown.push_str("\n---\n\n## Live response\n\n");
        push_markdown_body(&mut markdown, streaming_text);
    }

    markdown
}

fn push_markdown_body(markdown: &mut String, body: &str) {
    let body = body.trim();
    if body.is_empty() {
        markdown.push_str("_empty_\n");
        return;
    }
    markdown.push_str(body);
    if !body.ends_with('\n') {
        markdown.push('\n');
    }
}

fn split_view_placeholder_markdown() -> String {
    "# Split View\n\nMirror of the current chat. Open it while you scroll old context in the side pane and keep typing in the main composer.\n\nOnce the conversation has content, the full transcript will appear here with its own scroll position.\n".to_string()
}

fn fenced_block(language: &str, text: &str) -> String {
    let max_run = text
        .split('\n')
        .flat_map(|line| line.split(|ch| ch != '`'))
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(max_run.max(3) + 1);
    if language.trim().is_empty() {
        format!("{fence}\n{text}\n{fence}")
    } else {
        format!("{fence}{language}\n{text}\n{fence}")
    }
}

fn capitalize_role(role: &str) -> String {
    let mut chars = role.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Message".to_string(),
    }
}

fn hash_str(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|dur| dur.as_millis() as u64)
        .unwrap_or(0)
}
