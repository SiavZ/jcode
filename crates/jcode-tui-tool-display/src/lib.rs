// Purpose: Resolve tool aliases, truncate labels by terminal width and select the strongest diagnostic from tool output.
// Invariants: Keep diagnostic extraction independent of display truncation and preserve nonzero exit codes alongside causes.
// Outbound module/file tree:
// crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-tui-tool-display/src/tests.rs
// ├── external: serde_json [runtime]
// └── external: unicode_width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui-tool-display/src/tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_tool_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_02.rs
// ├── crates/jcode-tui/src/tui/info_widget_edited_paths.rs
// ├── crates/jcode-tui/src/tui/remote_diff.rs
// └── crates/jcode-tui/src/tui/session_picker/session_view.rs
#![deny(unsafe_code)]
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Map provider-side tool names to internal display names.
/// Mirrors Registry::resolve_tool_name so TUI surfaces show friendly names.
pub fn resolve_display_tool_name(name: &str) -> &str {
    match name {
        "communicate" => "swarm",
        "task" | "task_runner" => "subagent",
        "shell_exec" => "bash",
        "file_read" => "read",
        "file_write" => "write",
        "file_edit" => "edit",
        "file_glob" => "glob",
        "file_grep" => "grep",
        "todo_read" | "todo_write" | "todoread" | "todowrite" => "todo",
        other => other,
    }
}

pub fn canonical_tool_name(name: &str) -> &str {
    match name {
        "communicate" => "swarm",
        "Write" => "write",
        "Edit" => "edit",
        "MultiEdit" => "multiedit",
        "Patch" => "patch",
        "ApplyPatch" => "apply_patch",
        other => other,
    }
}

pub fn is_edit_tool_name(name: &str) -> bool {
    matches!(
        canonical_tool_name(name),
        "write" | "edit" | "multiedit" | "patch" | "apply_patch" | "replace"
    )
}

/// Canonical name refined by input shape, for diff and summary rendering.
/// `edit` with an `edits` array renders like the old `multiedit`, and
/// `apply_patch` carrying a unified diff renders like the old `patch`.
pub fn edit_render_name<'a>(name: &'a str, input: &serde_json::Value) -> &'a str {
    match canonical_tool_name(name) {
        "edit" if input.get("edits").is_some_and(|edits| edits.is_array()) => "multiedit",
        "apply_patch"
            if input
                .get("patch_text")
                .and_then(|text| text.as_str())
                .is_some_and(|text| {
                    !text.contains("*** Begin Patch")
                        && text.lines().any(|line| line.starts_with("+++ "))
                }) =>
        {
            "patch"
        }
        other => other,
    }
}

/// A compact diagnostic, independent of transport wrappers and UI truncation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolFailureSummary {
    pub reason: String,
    pub exit_code: Option<i32>,
}

fn exit_code(line: &str) -> Option<i32> {
    let lower = line.to_ascii_lowercase();
    let rest = [
        "exit status:",
        "exit code:",
        "exit code ",
        "exited with code ",
        "exited code ",
        "exited code",
    ]
    .iter()
    .find_map(|marker| lower.find(marker).map(|at| &line[at + marker.len()..]))?;
    let number = rest
        .trim_start()
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .next()?;
    match number.parse() {
        Ok(code) => Some(code),
        Err(error) => {
            jcode_logging::debug(&format!("Ignoring malformed tool exit status: {error}"));
            None
        }
    }
}

fn strip_wrappers(mut line: &str) -> (&str, u8) {
    let mut severity = 0;
    loop {
        line = line.trim();
        let lower = line.to_ascii_lowercase();
        if let Some(prefix) = ["error:", "failed:", "fatal:"]
            .iter()
            .find(|prefix| lower.starts_with(**prefix))
        {
            line = &line[prefix.len()..];
            severity = severity.max(if *prefix == "fatal:" { 65 } else { 50 });
            continue;
        }
        if let Some(rest) = line.strip_prefix('✗') {
            line = rest;
            severity = severity.max(50);
            continue;
        }
        if let Some(rest) = line.strip_prefix('[')
            && let Some((tag, tail)) = rest.split_once(']')
            && !tag.is_empty()
            && tag.chars().all(|c| c.is_ascii_alphanumeric() || "_-./".contains(c))
            // Uppercase errno and compiler codes are content, not transport labels.
            && !tag.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            line = tail;
            continue;
        }
        return (line.trim(), severity);
    }
}

fn display_prefix_by_width(s: &str, max_width: usize) -> &str {
    if max_width == 0 {
        return "";
    }
    let mut used = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > max_width {
            break;
        }
        used += cw;
        end = idx + ch.len_utf8();
    }
    &s[..end]
}

fn display_suffix_by_width(s: &str, max_width: usize) -> &str {
    if max_width == 0 {
        return "";
    }
    let mut used = 0usize;
    let mut start = s.len();
    for (idx, ch) in s.char_indices().rev() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > max_width {
            break;
        }
        used += cw;
        start = idx;
    }
    &s[start..]
}

pub fn truncate_middle_display(s: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let remaining = max_width.saturating_sub(1);
    let head = remaining / 2 + remaining % 2;
    let tail = remaining / 2;
    format!(
        "{}…{}",
        display_prefix_by_width(s, head),
        display_suffix_by_width(s, tail)
    )
}

/// Remove terminal control sequences for classification and compact display only.
/// The caller's original tool output remains untouched.
fn without_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for ch in chars.by_ref() {
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(ch) = chars.next() {
                    if ch == '\u{7}' || (ch == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Extract the strongest diagnostic across the entire output, without modifying
/// raw output or applying display-width limits. Wrappers and exit summaries are
/// weaker evidence than diagnostics and explicit cause chains.
pub fn parse_tool_failure(content: &str) -> Option<ToolFailureSummary> {
    let mut best: Option<(u8, String)> = None;
    let mut code = None;
    let mut cause_chain = false;
    let mut panic_location: Option<String> = None;
    let normalized = without_ansi(content);
    for raw in normalized.lines() {
        let raw = raw.trim_end();
        // Only a standalone timing record is metadata. A diagnostic may
        // legitimately contain the same text and must not be truncated.
        if raw.trim_start().starts_with("[tool timing:") && raw.ends_with(']') {
            continue;
        }
        let (mut line, marked) = strip_wrappers(raw);
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let is_exit = lower.starts_with("exit code:")
            || lower.starts_with("--- command finished with exit code:")
            || lower.starts_with("command exited")
            || lower.starts_with("process exited")
            || lower.starts_with("process didn't exit successfully");
        if is_exit
            && let Some(value) = exit_code(line)
            && value != 0
        {
            code = Some(value);
        }
        let mut score = marked;
        if let Some((tag, _)) = line.strip_prefix('[').and_then(|rest| rest.split_once(']'))
            && tag.starts_with('E')
            && tag.len() > 1
            && tag
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            score = 80;
        }
        if lower.starts_with("error[e") && line.contains("]:") {
            line = &line[5..];
            score = 80;
        }
        if lower.starts_with("caused by:") {
            cause_chain = true;
            line = line[10..].trim();
            score = 70;
        } else if cause_chain && raw.starts_with(char::is_whitespace) {
            if let Some((index, rest)) = line.split_once(':')
                && index.chars().all(|c| c.is_ascii_digit())
            {
                line = rest.trim();
            }
            score = 70;
        } else {
            cause_chain = false;
        }
        let mut panic_reason = None;
        if lower.starts_with("thread '") && lower.contains("panicked at") {
            panic_location = line
                .split_once("panicked at ")
                .and_then(|(_, location)| location.strip_suffix(':').map(str::to_string));
            score = 60;
        } else if let Some(location) = panic_location.take()
            && !lower.starts_with("note:")
            && !lower.starts_with("stack backtrace:")
            && !lower.starts_with("backtrace:")
            && !line.starts_with(|c: char| c.is_ascii_digit())
        {
            panic_reason = Some(format!("{location}: {line}"));
            score = 85;
        }
        if let Some((kind, _)) = line.split_once(':')
            && (kind.ends_with("Error") || kind.ends_with("Exception"))
            && kind
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        {
            score = 80;
        }
        if lower.contains("compile terminated by signal") {
            score = 60;
        }
        if lower == "status: failed" || lower == "failed to start" || lower == "terminated" {
            score = 20;
        }
        if is_exit
            || lower.starts_with("could not compile ")
            || lower.starts_with("aborting due to ")
        {
            score = if marked > 0 && !(is_exit && code.is_some()) {
                10
            } else {
                0
            };
        }
        let (reason, _) = strip_wrappers(line);
        if score > 0
            && !reason.is_empty()
            && best.as_ref().is_none_or(|(previous, _)| {
                score > *previous || (cause_chain && score == *previous)
            })
        {
            best = Some((score, panic_reason.unwrap_or_else(|| reason.to_string())));
        }
    }
    let reason = best
        .filter(|(score, _)| *score > 10 || code.is_none())
        .map(|(_, reason)| reason)
        .or_else(|| code.map(|code| format!("exit {code}")))?;
    Some(ToolFailureSummary {
        reason,
        exit_code: code,
    })
}

pub fn concise_tool_error_summary(content: &str) -> Option<String> {
    parse_tool_failure(content).map(|failure| failure.reason)
}

pub fn tool_output_looks_failed(content: &str) -> bool {
    parse_tool_failure(content).is_some()
}

#[cfg(test)]
mod tests;
