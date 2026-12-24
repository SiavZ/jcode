// Purpose: Describe read, multiedit, grep and agentgrep calls.
// Invariants: A missing agentgrep mode means grep, as in the tool schema.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tools/summary_files.rs
// ├── crates/jcode-base/src/message.rs
// └── crates/jcode-tui/src/tui/ui_tools/truncation.rs
use super::truncation::{
    truncate_identifier_display, truncate_middle_display, truncate_path_display,
    truncate_path_with_suffix, truncate_query_display, truncate_regex_display,
};
use crate::message::ToolCall;
use unicode_width::UnicodeWidthStr;

fn parse_agentgrep_smart_subject_relation(
    input: &serde_json::Value,
) -> (Option<&str>, Option<&str>) {
    let mut subject = None;
    let mut relation = None;

    if let Some(terms) = input.get("terms").and_then(|v| v.as_array()) {
        for term in terms {
            if let Some(term) = term.as_str() {
                if let Some(value) = term.strip_prefix("subject:") {
                    subject = Some(value);
                } else if let Some(value) = term.strip_prefix("relation:") {
                    relation = Some(value);
                }
            }
        }
    }

    if (subject.is_none() || relation.is_none())
        && let Some(query) = input.get("query").and_then(|v| v.as_str())
    {
        for term in query.split_whitespace() {
            if subject.is_none()
                && let Some(value) = term.strip_prefix("subject:")
            {
                subject = Some(value);
            } else if relation.is_none()
                && let Some(value) = term.strip_prefix("relation:")
            {
                relation = Some(value);
            }
        }
    }

    (subject, relation)
}

pub(super) fn read_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let path = tool
        .input
        .get("file_path")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let start_line = tool.input.get("start_line").and_then(|v| v.as_u64());
    let end_line = tool.input.get("end_line").and_then(|v| v.as_u64());
    let offset = tool.input.get("offset").and_then(|v| v.as_u64());
    let limit = tool.input.get("limit").and_then(|v| v.as_u64());
    match (start_line, end_line, offset, limit) {
        (Some(start), Some(end), _, _) => {
            let suffix = format!(":{}-{}", start, end);
            max_width
                .map(|w| truncate_path_with_suffix(path, suffix.as_str(), w))
                .unwrap_or_else(|| format!("{}{}", path, suffix))
        }
        (Some(start), None, _, _) => {
            let suffix = format!(":{}-", start);
            max_width
                .map(|w| truncate_path_with_suffix(path, suffix.as_str(), w))
                .unwrap_or_else(|| format!("{}{}", path, suffix))
        }
        (None, Some(end), _, _) => {
            let suffix = format!(":1-{}", end);
            max_width
                .map(|w| truncate_path_with_suffix(path, suffix.as_str(), w))
                .unwrap_or_else(|| format!("{}{}", path, suffix))
        }
        (None, None, Some(o), Some(l)) => {
            let suffix = format!(":{}-{}", o, o.saturating_add(l));
            max_width
                .map(|w| truncate_path_with_suffix(path, suffix.as_str(), w))
                .unwrap_or_else(|| format!("{}{}", path, suffix))
        }
        (None, None, Some(o), None) => {
            let suffix = format!(":{}", o);
            max_width
                .map(|w| truncate_path_with_suffix(path, suffix.as_str(), w))
                .unwrap_or_else(|| format!("{}{}", path, suffix))
        }
        _ => max_width
            .map(|w| truncate_path_display(path, w))
            .unwrap_or_else(|| path.to_string()),
    }
}

pub(super) fn multiedit_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let path = tool
        .input
        .get("file_path")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let count = tool
        .input
        .get("edits")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let suffix = if count == 1 {
        " (1 edit)".to_string()
    } else {
        format!(" ({count} edits)")
    };
    max_width
        .map(|w| truncate_path_with_suffix(path, suffix.as_str(), w))
        .unwrap_or_else(|| format!("{}{}", path, suffix))
}

pub(super) fn grep_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);
    let pattern = tool
        .input
        .get("pattern")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let path = tool.input.get("path").and_then(|v| v.as_str());
    if let Some(p) = path {
        if let Some(width) = max_width {
            let infix = "'";
            let middle = "' in ";
            let min_path = 8usize.min(width.saturating_sub(6));
            let mut path_budget = (width / 3).max(min_path);
            if path_budget >= width {
                path_budget = width / 2;
            }
            let pattern_budget = width
                .saturating_sub(path_budget)
                .saturating_sub(UnicodeWidthStr::width(middle));
            let path_summary = truncate_path_display(p, path_budget.max(4));
            let pattern_summary = truncate_regex_display(pattern, pattern_budget.max(4));
            let combined = format!("{}{}{}{}", infix, pattern_summary, middle, path_summary);
            if UnicodeWidthStr::width(combined.as_str()) <= width {
                combined
            } else {
                truncate_middle_display(combined.as_str(), width)
            }
        } else {
            format!("'{}' in {}", truncate_regex_display(pattern, 30), p)
        }
    } else {
        let budget = bounded(40).saturating_sub(2);
        format!("'{}'", truncate_regex_display(pattern, budget))
    }
}

pub(super) fn agentgrep_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);
    // agentgrep defaults to grep mode when `mode` is omitted. Mirror the
    // tool schema here so batch sub-call rows still show the useful
    // query/path summary instead of the unhelpful bare `grep` label.
    let mode = tool
        .input
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("grep");
    match mode {
        "grep" | "find" => {
            let query = tool
                .input
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if query.is_empty() {
                mode.to_string()
            } else {
                format!(
                    "{} '{}'",
                    mode,
                    truncate_query_display(query, bounded(36).saturating_sub(mode.len() + 3))
                )
            }
        }
        "smart" => {
            let (subject, relation) = parse_agentgrep_smart_subject_relation(&tool.input);

            match (subject, relation) {
                (Some(subject), Some(relation)) => format!(
                    "smart {}:{}",
                    truncate_identifier_display(subject, bounded(18)),
                    truncate_identifier_display(relation, bounded(14))
                ),
                _ => "smart".to_string(),
            }
        }
        other => other.to_string(),
    }
}
