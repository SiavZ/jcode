// Purpose: Turn a background task message into a structured update.
// Invariants: Text that is not a task message gives no update.
// Outbound module/file tree:
// src/cli/acp/jcode_ext/background_tasks.rs
// ├── crates/jcode-base/src/message.rs
// └── src/cli/acp/jcode_ext.rs
use super::*;

/// Parse jcode's background-task notification text (the same parsers the TUI
/// uses) into a structured `_jcode/background_task` update.
#[allow(clippy::manual_ok_err)] // Explicit for the swallowed-error ratchet.
pub(in crate::cli::acp) fn background_task(session_id: &str, message: &str) -> Option<Value> {
    use crate::message::{
        parse_background_task_notification_markdown as finished,
        parse_background_task_progress_notification_markdown as progress,
        parse_background_task_started_notification_markdown as started,
    };
    if let Some(task) = started(message) {
        return Some(
            json!({"sessionId":session_id,"taskId":task.task_id,"status":"running",
            "kind":task_kind(&task.label),"label":task.label}),
        );
    }
    if let Some(task) = progress(message) {
        let label = task.display_name.unwrap_or_else(|| task.tool_name.clone());
        return Some(
            json!({"sessionId":session_id,"taskId":task.task_id,"status":"running",
            "kind":task_kind(&task.tool_name),"label":label,"toolName":task.tool_name,
            "progress":{"percent":task.percent,"summary":task.summary}}),
        );
    }
    let task = finished(message)?;
    let label = task.display_name.unwrap_or_else(|| task.tool_name.clone());
    // A superseded task was replaced by a newer one; it is finished, not failed.
    let status = match task.status.to_ascii_lowercase().as_str() {
        s if s.contains("fail") => "failed",
        s if s.contains("running") => "running",
        _ => "completed",
    };
    let exit_code =
        task.exit_label
            .strip_prefix("exit ")
            .and_then(|code| match code.parse::<i64>() {
                Ok(code) => Some(code),
                Err(_) => None, // Human-readable task labels need not contain an exit code.
            });
    let duration = match task.duration.trim_end_matches('s').parse::<f64>() {
        Ok(duration) => Some(duration),
        Err(_) => None,
    };
    Some(
        json!({"sessionId":session_id,"taskId":task.task_id,"status":status,
        "kind":task_kind(&task.tool_name),"label":label,
        "toolName":task.tool_name,"durationSecs":duration,
        "exitCode":exit_code,"failureSummary":task.failure_summary,"outputPreview":task.preview}),
    )
}

/// T3's background roster kind, from a tool name or a Claude Code "kind: what" label.
fn task_kind(name: &str) -> &'static str {
    let name = name
        .split(':')
        .next()
        .unwrap_or(name)
        .trim()
        .trim_matches('`');
    match name {
        "bash" | "shell" | "selfdev" => "command",
        "monitor" => "monitor",
        "subagent" | "teammate" | "cloud session" => "subagent",
        _ => "background_task",
    }
}
