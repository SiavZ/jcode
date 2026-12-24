// Purpose: Resolve tool aliases, truncate labels by terminal width and select the strongest diagnostic from tool output.
// Invariants: Keep diagnostic extraction independent of display truncation and preserve nonzero exit codes alongside causes.
// Outbound module/file tree:
// crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-tui-tool-display/src/diagnostic_tests.rs
// ├── crates/jcode-tui-tool-display/src/shell.rs
// ├── crates/jcode-tui-tool-display/src/tests.rs
// ├── external: serde_json [runtime]
// └── external: unicode_width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui-tool-display/src/diagnostic_tests.rs
// ├── crates/jcode-tui-tool-display/src/diagnostic_tests/call_outcomes.rs
// ├── crates/jcode-tui-tool-display/src/tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_tool_input.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_02.rs
// ├── crates/jcode-tui/src/tui/info_widget_edited_paths.rs
// ├── crates/jcode-tui/src/tui/remote_diff.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// ├── crates/jcode-tui/src/tui/ui_diff/change_counts.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_task.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_batch_children.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_tests/test_state.rs
// ├── crates/jcode-tui/src/tui/ui_todo_changes.rs
// ├── crates/jcode-tui/src/tui/ui_tools.rs
// └── crates/jcode-tui/src/tui/ui_tools/summary.rs
#![deny(unsafe_code)]
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub use jcode_tool_types::failure::{
    ToolFailureSummary, final_exit, parse_known_tool_failure, parse_tool_failure,
};
mod shell;

#[cfg(test)]
mod diagnostic_tests;

/// Map provider-side tool names to internal display names.
/// Mirrors Registry::resolve_tool_name so TUI surfaces show friendly names.
pub fn resolve_display_tool_name(name: &str) -> &str {
    let name = name.strip_prefix("functions.").unwrap_or(name);
    match name {
        "communicate" => "swarm",
        "task" | "task_runner" => "subagent",
        "shell_exec" | "shell" | "Bash" => "bash",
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
    let name = name.strip_prefix("functions.").unwrap_or(name);
    match name {
        "shell_exec" | "shell" | "Bash" => "bash",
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

pub fn concise_tool_error_summary(content: &str) -> Option<String> {
    parse_tool_failure(content).map(|failure| failure.reason)
}

fn is_null(value: &serde_json::Value, key: &str) -> bool {
    value.get(key).is_some_and(serde_json::Value::is_null)
}

fn null_edit(input: &serde_json::Value) -> Option<(usize, usize)> {
    let edits = input.get("edits")?.as_array()?;
    let index = edits.iter().position(|edit| is_null(edit, "replace_all"))?;
    Some((index, edits.len()))
}

/// Completed rows discard tool payloads. Preserve just the evidence needed to
/// diagnose an explicit null, including the original edit position and count.
pub fn retain_null_argument_context(
    name: &str,
    input: &serde_json::Value,
    compact: &mut serde_json::Value,
) {
    let Some(fields) = compact.as_object_mut() else {
        return;
    };
    let key = match jcode_tool_types::resolve_tool_name(name) {
        "edit" => {
            if let Some((index, count)) = null_edit(input) {
                let mut edits = vec![serde_json::Value::Null; count];
                edits[index] = serde_json::json!({"replace_all": null});
                fields.insert("edits".into(), edits.into());
            }
            "replace_all"
        }
        "schedule" => "relevant_files",
        _ => return,
    };
    if is_null(input, key) {
        fields.insert(key.into(), serde_json::Value::Null);
    }
}

/// Serde's type error doesn't carry a field path. Name the field only when
/// both the receipt and the actual call agree. Missing keys are not nulls.
fn null_argument_reason(name: &str, input: &serde_json::Value, reason: &str) -> Option<String> {
    match (name, reason) {
        ("edit", "invalid type: null, expected a boolean") => {
            let hint = "replace_all must be true or false, not null";
            if let Some((index, _)) = null_edit(input) {
                return Some(format!("Edit {}: {hint}", index + 1));
            }
            is_null(input, "replace_all").then(|| hint.to_string())
        }
        ("schedule", "invalid type: null, expected a sequence")
            if is_null(input, "relevant_files") =>
        {
            Some("relevant_files must be a list, not null (use [] for none)".into())
        }
        _ => None,
    }
}

/// Remote clients add `[tool] ` to the original receipt. Remove only a label
/// matching this call, not an errno, task status, or arbitrary bracketed data.
pub fn tool_receipt<'a>(name: &str, content: &'a str) -> &'a str {
    use jcode_tool_types::{failure::without_timing, resolve_tool_name};
    let content = without_timing(content);
    if let Some((label, body)) = content.strip_prefix('[').and_then(|s| s.split_once(']'))
        && !name.is_empty()
        && resolve_tool_name(label) == resolve_tool_name(name)
    {
        return without_timing(body);
    }
    content
}

// A transport error can have no message, or put it below a stack of wrappers.
// Only fall back to a plain line if the header itself proves an error.
fn wrapper_only_error(name: &str, text: &str) -> Option<String> {
    let mut lines = text.lines();
    let mut header = lines.next()?.trim();
    loop {
        let rest = header
            .strip_prefix("Error:")
            .or_else(|| header.strip_prefix("Failed:"))
            .or_else(|| header.strip_prefix("[Error]"))?;
        if header.starts_with("[Error]") && !rest.trim().is_empty() {
            return Some(rest.trim().to_string());
        }
        header = tool_receipt(name, rest);
        if header.is_empty() {
            return Some(
                lines
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or("No diagnostic captured")
                    .to_string(),
            );
        }
    }
}

/// A multi-wait returns rows rather than a single Status field. A missing
/// receipt is a warning about verification, not evidence the command ran.
fn background_issue(text: &str) -> Option<String> {
    let text = text
        .strip_prefix("Error:")
        .map_or(text, |body| tool_receipt("bg", body));
    if text.starts_with("Multi-task wait returned: ") {
        let mut total = 0;
        let mut failed = 0;
        for status in text.lines().filter_map(|line| {
            let (_, task) = line.strip_prefix("- ")?.split_once(" · ")?;
            Some(task.rsplit_once(" · ")?.1)
        }) {
            total += 1;
            if status == "failed" {
                failed += 1;
            }
        }
        if failed > 0 {
            return Some(format!("{failed} of {total} background tasks failed"));
        }
    }
    if text.starts_with("Task: ")
        && text
            .lines()
            .take_while(|line| *line != "Output preview:")
            .any(|line| line.starts_with("Status: unknown (no receipt)"))
    {
        return Some("No receipt: verify the outcome before retrying".into());
    }
    None
}

/// The runner reports tool errors explicitly and appends a nonzero exit to
/// failed commands. Without either, inspection tools can quote diagnostics
/// verbatim without failing themselves. Keep input values out of the reason.
pub fn failure_reason_for_call(
    name: &str,
    input: &serde_json::Value,
    content: &str,
) -> Option<String> {
    let content = tool_receipt(name, content);
    let name = jcode_tool_types::resolve_tool_name(name);
    if name == "bg"
        && let Some(issue) = background_issue(content)
    {
        return Some(issue);
    }
    let shell_exit = (name == "bash").then(|| final_exit(content)).flatten();
    if shell_exit == Some(0) {
        return None;
    }
    let failure = parse_tool_failure(content);
    let command = input.get("command").and_then(|v| v.as_str());
    // A quoted, unfinished file diff can hide the real footer from the
    // diagnostic scan and leave behind an unrelated earlier exit code.
    if let Some(code) = shell_exit
        && failure
            .as_ref()
            .is_none_or(ToolFailureSummary::is_exit_only)
    {
        return Some(
            match command.and_then(|cmd| shell::shell_exit_hint(cmd, code)) {
                Some(hint) => format!("{hint} · exit {code}"),
                None => format!("exit {code}"),
            },
        );
    }
    let Some(failure) = failure else {
        return wrapper_only_error(name, content);
    };
    if let Some(reason) = null_argument_reason(name, input, &failure.reason) {
        return Some(reason);
    }
    // An inspection may print an old exit followed by more log entries.
    // A real shell failure has its own terminal footer, not just an inner code.
    if shell_exit.is_none() {
        let explicit = [
            "Error:",
            "[Error]",
            "Failed:",
            "[Skipped",
            "[Tool '",
            "Tool output missing",
            "[stderr]",
            "✗",
        ]
        .iter()
        .any(|prefix| content.starts_with(prefix));
        if !explicit
            && (matches!(
                name,
                "read" | "agentgrep" | "session_search" | "conversation_search"
            ) || name == "bash" && command.is_some_and(shell::prints_data))
        {
            return None;
        }
    }
    Some(failure.reason)
}

pub fn tool_output_looks_failed(content: &str) -> bool {
    parse_tool_failure(content).is_some()
}

#[cfg(test)]
mod tests;
