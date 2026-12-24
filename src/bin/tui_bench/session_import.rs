// Purpose: Turn a saved session into benchmark messages.
// Invariants: The session is read only.
// Outbound module/file tree:
// src/bin/tui_bench/session_import.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── external: std [runtime]
use jcode::message::{ContentBlock, Role};
use jcode::session::{Session, StoredDisplayRole};
use jcode::side_panel::{
    SidePanelPage, SidePanelPageFormat, SidePanelPageSource, SidePanelSnapshot,
};
use jcode::tui::DisplayMessage;
use std::fs;

pub(super) fn session_to_display_messages(
    session: &Session,
    max_messages: usize,
) -> Vec<DisplayMessage> {
    let start = session.messages.len().saturating_sub(max_messages);
    let mut out = Vec::new();

    for message in session.messages.iter().skip(start) {
        let text = stored_message_visible_text(message);
        if text.trim().is_empty() {
            continue;
        }
        let display_msg = match message.display_role {
            Some(StoredDisplayRole::JarvisUser) => DisplayMessage::jarvis_user(text),
            Some(StoredDisplayRole::System | StoredDisplayRole::FileActivity) => {
                DisplayMessage::system(text)
            }
            Some(StoredDisplayRole::BackgroundTask) => DisplayMessage::background_task(text),
            None => match message.role {
                Role::User => DisplayMessage::user(text),
                Role::Assistant => DisplayMessage::assistant(text),
            },
        };
        out.push(display_msg);
    }

    if out.is_empty() {
        out.push(DisplayMessage::assistant(format!(
            "Loaded session {} for side-panel benchmarking.",
            session.id
        )));
    }

    out
}

fn stored_message_visible_text(message: &jcode::session::StoredMessage) -> String {
    let mut parts = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text, .. } | ContentBlock::Reasoning { text } => {
                if !text.trim().is_empty() {
                    parts.push(text.trim().to_string());
                }
            }
            ContentBlock::ToolUse { name, input, .. } => {
                parts.push(format!("[tool:{} {}]", name, input));
            }
            ContentBlock::ToolResult { content, .. } => {
                if !content.trim().is_empty() {
                    parts.push(content.trim().to_string());
                }
            }
            ContentBlock::Image { media_type, .. } => parts.push(format!("[image:{media_type}]")),
            ContentBlock::Video { media_type, .. } => parts.push(format!("[video:{media_type}]")),
            ContentBlock::OpenAICompaction { .. }
            | ContentBlock::AnthropicThinking { .. }
            | ContentBlock::ReasoningTrace { .. }
            | ContentBlock::OpenAIReasoning { .. }
            | ContentBlock::ToolReference { .. }
            | ContentBlock::ProviderNative { .. } => {}
        }
    }
    parts.join("\n\n")
}

pub(super) fn reconstruct_side_panel_snapshot_from_session(session: &Session) -> SidePanelSnapshot {
    use std::collections::HashMap;

    let mut pages: HashMap<String, SidePanelPage> = HashMap::new();
    let mut focused_page_id: Option<String> = None;
    let mut revision = 1u64;

    for message in &session.messages {
        for block in &message.content {
            let ContentBlock::ToolUse { name, input, .. } = block else {
                continue;
            };
            if name != "side_panel" {
                continue;
            }

            let action = input
                .get("action")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            match action {
                "write" | "append" => {
                    let Some(page_id) = input.get("page_id").and_then(|value| value.as_str())
                    else {
                        continue;
                    };
                    let title = input
                        .get("title")
                        .and_then(|value| value.as_str())
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or(page_id)
                        .to_string();
                    let content = input
                        .get("content")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default();
                    let page = pages
                        .entry(page_id.to_string())
                        .or_insert_with(|| SidePanelPage {
                            id: page_id.to_string(),
                            title: title.clone(),
                            file_path: format!("session://{}/{}.md", session.id, page_id),
                            format: SidePanelPageFormat::Markdown,
                            pdf_data: None,
                            source: SidePanelPageSource::Managed,
                            content: String::new(),
                            updated_at_ms: revision,
                        });
                    page.title = title;
                    if action == "append"
                        && !page.content.is_empty()
                        && !page.content.ends_with('\n')
                    {
                        page.content.push('\n');
                    }
                    if action == "append" {
                        page.content.push_str(content);
                    } else {
                        page.content = content.to_string();
                    }
                    page.updated_at_ms = revision;
                    if input
                        .get("focus")
                        .and_then(|value| value.as_bool())
                        .unwrap_or(true)
                    {
                        focused_page_id = Some(page_id.to_string());
                    }
                    revision = revision.saturating_add(1);
                }
                "load" => {
                    let page_id = input
                        .get("page_id")
                        .and_then(|value| value.as_str())
                        .or_else(|| {
                            input
                                .get("file_path")
                                .and_then(|value| value.as_str())
                                .and_then(|path| {
                                    std::path::Path::new(path)
                                        .file_stem()
                                        .and_then(|stem| stem.to_str())
                                })
                        });
                    let Some(page_id) = page_id else {
                        continue;
                    };
                    let Some(file_path) = input.get("file_path").and_then(|value| value.as_str())
                    else {
                        continue;
                    };
                    let title = input
                        .get("title")
                        .and_then(|value| value.as_str())
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or(page_id)
                        .to_string();
                    let content = fs::read_to_string(file_path).unwrap_or_default();
                    pages.insert(
                        page_id.to_string(),
                        SidePanelPage {
                            id: page_id.to_string(),
                            title,
                            file_path: file_path.to_string(),
                            format: SidePanelPageFormat::Markdown,
                            pdf_data: None,
                            source: SidePanelPageSource::LinkedFile,
                            content,
                            updated_at_ms: revision,
                        },
                    );
                    if input
                        .get("focus")
                        .and_then(|value| value.as_bool())
                        .unwrap_or(true)
                    {
                        focused_page_id = Some(page_id.to_string());
                    }
                    revision = revision.saturating_add(1);
                }
                "focus" => {
                    if let Some(page_id) = input.get("page_id").and_then(|value| value.as_str()) {
                        focused_page_id = Some(page_id.to_string());
                    }
                }
                "delete" => {
                    if let Some(page_id) = input.get("page_id").and_then(|value| value.as_str()) {
                        pages.remove(page_id);
                        if focused_page_id.as_deref() == Some(page_id) {
                            focused_page_id = None;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut pages: Vec<SidePanelPage> = pages.into_values().collect();
    pages.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    if focused_page_id.is_none() {
        focused_page_id = pages.first().map(|page| page.id.clone());
    }

    SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id,
        pages,
    }
}
