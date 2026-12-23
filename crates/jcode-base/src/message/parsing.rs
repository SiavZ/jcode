// Purpose: Recover task fields from started, progress and completion cards and recognize legacy wakes.
// Invariants: Accept legacy inline progress and normalized line endings. Reject incomplete completion cards and avoid scanning ordinary prompts.
// Outbound module/file tree:
// crates/jcode-base/src/message/parsing.rs
// ├── crates/jcode-base/src/message/redaction.rs
// ├── external: regex [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/message/parsing.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/tests/notifications.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_progress.rs
// └── crates/jcode-tui/src/tui/ui_messages/background_task.rs
use super::redaction::compile_static_regex;
use regex::Regex;
use std::sync::OnceLock;

/// Legacy persisted wakes can retain the provider's user role even though
/// their display role is a background notification, never a human prompt.
pub fn is_background_task_notification_content(content: &str) -> bool {
    let trimmed = content.trim_start();
    if trimmed.starts_with("🐝 **Swarm await finished**")
        || super::hosted_swarm_wait_outcome(trimmed).is_some()
    {
        return true;
    }
    // Both parsers anchor on a `**Background task` header. Bail out before
    // they normalize (allocate a full copy of) every message on every frame.
    if !trimmed.starts_with("**Background task") {
        return false;
    }
    parse_background_task_notification_markdown(content).is_some()
        || parse_background_task_progress_notification_markdown(content).is_some()
}

/// Normalize CRLF/CR to LF, borrowing when the input has no carriage returns
/// (the common case) so per-frame role checks do not copy every message.
pub(super) fn normalize_line_endings(content: &str) -> std::borrow::Cow<'_, str> {
    if content.contains('\r') {
        std::borrow::Cow::Owned(content.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(content)
    }
}

fn parse_background_task_header_label(label: &str) -> (String, Option<String>) {
    static NAMED_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static TOOL_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let named_re = NAMED_RE
        .get_or_init(|| {
            compile_static_regex(r"^`(?P<display_name>[^`]+)` \(`(?P<tool_name>[^`]+)`\)$")
        })
        .as_ref();
    if let Some(captures) = named_re.and_then(|re| re.captures(label)) {
        return (
            captures["tool_name"].to_string(),
            Some(captures["display_name"].to_string()),
        );
    }

    let tool_re = TOOL_RE
        .get_or_init(|| compile_static_regex(r"^`(?P<tool_name>[^`]+)`$"))
        .as_ref();
    if let Some(captures) = tool_re.and_then(|re| re.captures(label)) {
        return (captures["tool_name"].to_string(), None);
    }

    (label.trim().to_string(), None)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBackgroundTaskStartedNotification {
    pub task_id: String,
    pub label: String,
}

pub fn parse_background_task_started_notification_markdown(
    content: &str,
) -> Option<ParsedBackgroundTaskStartedNotification> {
    let header = content.trim().lines().next()?.trim();
    let rest = header.strip_prefix("**Background task started** `")?;
    let (task_id, label) = rest.split_once("` · `")?;
    // A multi-line label closes its backtick on a later line.
    let label = label.strip_suffix('`').unwrap_or(label);
    if task_id.is_empty() || label.is_empty() {
        return None;
    }
    Some(ParsedBackgroundTaskStartedNotification {
        task_id: task_id.to_string(),
        label: label.to_string(),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedBackgroundTaskProgressNotification {
    pub task_id: String,
    pub tool_name: String,
    pub display_name: Option<String>,
    pub detail: String,
    pub summary: String,
    pub source: Option<String>,
    pub percent: Option<f32>,
}

fn split_progress_source(detail: &str) -> (String, Option<String>) {
    for source in ["reported", "parsed", "estimated"] {
        let suffix = format!(" ({source})");
        if let Some(summary) = detail.strip_suffix(&suffix) {
            return (summary.trim().to_string(), Some(source.to_string()));
        }
    }
    (detail.trim().to_string(), None)
}

fn strip_progress_bar_prefix(summary: &str) -> &str {
    if summary.starts_with('[')
        && let Some((bar, rest)) = summary.split_once("] ")
        && bar.chars().all(|ch| matches!(ch, '[' | '#' | '-'))
    {
        return rest.trim();
    }
    summary.trim()
}

fn parse_progress_percent(summary: &str) -> Option<f32> {
    static PERCENT_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let percent_re = PERCENT_RE
        .get_or_init(|| compile_static_regex(r"(?P<percent>[0-9]+(?:\.[0-9]+)?)%"))
        .as_ref()?;
    let captures = percent_re.captures(summary)?;
    captures["percent"].parse::<f32>().ok()
}

pub fn parse_background_task_progress_notification_markdown(
    content: &str,
) -> Option<ParsedBackgroundTaskProgressNotification> {
    static HEADER_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static INLINE_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let normalized = normalize_line_endings(content);
    let trimmed = normalized.trim();

    let header_re = HEADER_RE
        .get_or_init(|| {
            compile_static_regex(
                r"^\*\*Background task progress\*\* `(?P<task_id>[^`]+)` · (?P<label>.+)$",
            )
        })
        .as_ref()?;
    let inline_re = INLINE_RE
        .get_or_init(|| {
            compile_static_regex(
                r"^\*\*Background task progress\*\* `(?P<task_id>[^`]+)` · (?P<label>.+?) · (?P<detail>.+)$",
            )
        })
        .as_ref()?;

    let (task_id, tool_name, display_name, detail) =
        if let Some(captures) = inline_re.captures(trimmed) {
            let (tool_name, display_name) = parse_background_task_header_label(&captures["label"]);
            (
                captures["task_id"].to_string(),
                tool_name,
                display_name,
                captures["detail"].trim().to_string(),
            )
        } else {
            let mut lines = trimmed.lines();
            let header = lines.next()?.trim();
            let captures = header_re.captures(header)?;
            let (tool_name, display_name) = parse_background_task_header_label(&captures["label"]);
            let detail = lines
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if detail.is_empty() {
                return None;
            }
            (
                captures["task_id"].to_string(),
                tool_name,
                display_name,
                detail,
            )
        };

    let (summary_with_bar, source) = split_progress_source(&detail);
    let summary = strip_progress_bar_prefix(&summary_with_bar).to_string();
    let percent = parse_progress_percent(&summary);

    Some(ParsedBackgroundTaskProgressNotification {
        task_id,
        tool_name,
        display_name,
        detail,
        summary,
        source,
        percent,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBackgroundTaskNotification {
    pub task_id: String,
    pub tool_name: String,
    pub display_name: Option<String>,
    pub status: String,
    pub duration: String,
    pub exit_label: String,
    pub failure_summary: Option<String>,
    pub preview: Option<String>,
    pub full_output_command: String,
}

pub fn parse_background_task_notification_markdown(
    content: &str,
) -> Option<ParsedBackgroundTaskNotification> {
    static HEADER_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static FULL_OUTPUT_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let header_re = HEADER_RE
        .get_or_init(|| {
            compile_static_regex(
                r"^\*\*Background task\*\* `(?P<task_id>[^`]+)` · (?P<label>.+?) · (?P<status>.+?) · (?P<duration>[0-9]+(?:\.[0-9]+)?s) · (?P<exit_label>.+)$",
            )
        })
        .as_ref()?;
    let full_output_re = FULL_OUTPUT_RE
        .get_or_init(|| compile_static_regex(r#"^_Full output:_ `(?P<command>[^`]+)`$"#))
        .as_ref()?;

    let normalized = normalize_line_endings(content);
    // Blank lines and even apparent metadata inside the fence are just
    // output. Only the surrounding sections belong to the notification.
    let (metadata, preview, footer) = match normalized.split_once("\n\n```text\n") {
        Some((head, body)) => {
            let (preview, footer) = body.split_once("\n```")?;
            (head, Some(preview.to_string()), footer)
        }
        None => (normalized.as_ref(), None, ""),
    };
    let mut sections = metadata.split("\n\n").chain(footer.split("\n\n"));
    let header = sections.next()?.trim();
    let captures = header_re.captures(header)?;
    let (tool_name, display_name) = parse_background_task_header_label(&captures["label"]);

    let mut failure_summary: Option<String> = None;
    let mut full_output_command: Option<String> = None;

    for section in sections {
        let trimmed = section.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(captures) = full_output_re.captures(trimmed) {
            full_output_command = Some(captures["command"].to_string());
            continue;
        }

        if let Some(summary) = trimmed.strip_prefix("_Failure:_ ") {
            failure_summary = Some(summary.to_string());
        }
    }

    Some(ParsedBackgroundTaskNotification {
        task_id: captures["task_id"].to_string(),
        tool_name,
        display_name,
        status: captures["status"].to_string(),
        duration: captures["duration"].to_string(),
        exit_label: captures["exit_label"].to_string(),
        failure_summary,
        preview,
        full_output_command: full_output_command?,
    })
}
