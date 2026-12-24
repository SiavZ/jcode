// Purpose: Describe mail, schedule, memory, initiative and side panel calls.
// Invariants: Always show the action, even if its target is missing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tools/summary_actions.rs
// ├── crates/jcode-base/src/message.rs
// └── crates/jcode-tui/src/tui/ui_tools/truncation.rs
use super::truncation::{
    truncate_end_display, truncate_identifier_display, truncate_middle_display,
    truncate_query_display,
};
use crate::message::ToolCall;

pub(super) fn gmail_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);
    let action = tool
        .input
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("gmail");
    let detail = match action {
        "search" | "threads" => tool.input.get("query").and_then(|v| v.as_str()).map(|q| {
            format!(
                "'{}'",
                truncate_query_display(q, bounded(40).saturating_sub(2))
            )
        }),
        "read" | "trash" | "modify_labels" => tool
            .input
            .get("message_id")
            .and_then(|v| v.as_str())
            .map(|id| truncate_identifier_display(id, bounded(20))),
        "thread" => tool
            .input
            .get("thread_id")
            .and_then(|v| v.as_str())
            .map(|id| truncate_identifier_display(id, bounded(20))),
        "draft" | "send" => tool
            .input
            .get("to")
            .and_then(|v| v.as_str())
            .map(|to| format!("→ {}", truncate_end_display(to, bounded(30))))
            .or_else(|| {
                tool.input
                    .get("subject")
                    .and_then(|v| v.as_str())
                    .map(|s| format!("'{}'", truncate_end_display(s, bounded(30))))
            }),
        "send_draft" => tool
            .input
            .get("draft_id")
            .and_then(|v| v.as_str())
            .map(|id| truncate_identifier_display(id, bounded(20))),
        _ => None,
    };
    match detail {
        Some(detail) => format!("{} {}", action, detail),
        None => action.to_string(),
    }
}

pub(super) fn schedule_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);
    let action = tool
        .input
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("create");
    let detail = match action {
        "create" => tool.input.get("task").and_then(|v| v.as_str()).map(|t| {
            format!(
                "'{}'",
                truncate_end_display(t, bounded(40).saturating_sub(2))
            )
        }),
        "cancel" => tool
            .input
            .get("schedule_id")
            .and_then(|v| v.as_str())
            .map(|id| truncate_identifier_display(id, bounded(20))),
        _ => None,
    };
    match detail {
        Some(detail) => format!("{} {}", action, detail),
        None => action.to_string(),
    }
}

pub(super) fn memory_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);
    let action = tool
        .input
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("memory");
    match action {
        "remember" => {
            let content = tool
                .input
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            format!("remember: {}", truncate_end_display(content, bounded(35)))
        }
        "recall" => {
            let query = tool.input.get("query").and_then(|v| v.as_str());
            if let Some(q) = query {
                format!(
                    "recall '{}'",
                    truncate_query_display(q, bounded(35).saturating_sub(2))
                )
            } else {
                "recall (recent)".to_string()
            }
        }
        "search" => {
            let query = tool
                .input
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            format!(
                "search '{}'",
                truncate_query_display(query, bounded(35).saturating_sub(2))
            )
        }
        "forget" => match tool.input.get("id").and_then(|v| v.as_str()) {
            Some(id) => format!("forget {}", truncate_identifier_display(id, bounded(30))),
            None => "forget".to_string(),
        },
        "tag" => match tool.input.get("id").and_then(|v| v.as_str()) {
            Some(id) => format!("tag {}", truncate_identifier_display(id, bounded(30))),
            None => "tag".to_string(),
        },
        "link" => "link".to_string(),
        "related" => match tool.input.get("id").and_then(|v| v.as_str()) {
            Some(id) => format!("related {}", truncate_identifier_display(id, bounded(30))),
            None => "related".to_string(),
        },
        _ => action.to_string(),
    }
}

pub(super) fn initiative_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);
    let action = tool
        .input
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("initiative");
    let id = tool.input.get("id").and_then(|v| v.as_str());
    let title = tool.input.get("title").and_then(|v| v.as_str());
    match (action, id, title) {
        ("create", _, Some(title)) => format!(
            "create '{}'",
            truncate_end_display(title, bounded(30).saturating_sub(2))
        ),
        ("show" | "focus" | "update" | "checkpoint", Some(id), _) => {
            format!(
                "{} {}",
                action,
                truncate_identifier_display(id, bounded(30))
            )
        }
        ("resume", _, _) => "resume".to_string(),
        _ => action.to_string(),
    }
}

pub(super) fn panel_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let action =
        tool.input
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or(if tool.name == "panel" {
                "spawn"
            } else {
                "side_panel"
            });
    let target = tool
        .input
        .get("title")
        .or_else(|| tool.input.get("panel_id"))
        .or_else(|| tool.input.get("page_id"))
        .or_else(|| tool.input.get("file_path"))
        .and_then(|v| v.as_str());
    if let Some(target) = target {
        let target = max_width
            .map(|w| truncate_middle_display(target, w.saturating_sub(action.len() + 1)))
            .unwrap_or_else(|| target.to_string());
        format!("{} {}", action, target).trim().to_string()
    } else {
        action.to_string()
    }
}
