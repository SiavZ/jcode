//! Background task management tool
//!
//! Allows the agent to list, wait on, inspect, read output from, and manage
//! background tasks.

use super::{Tool, ToolContext, ToolOutput};
use crate::background;
use crate::bus::BackgroundTaskStatus;
use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::{Duration, Instant};

fn default_watch_notify() -> bool {
    true
}

fn default_wait_return_on_progress() -> bool {
    true
}

const DEFAULT_WAIT_SECONDS: u64 = 60;
const MAX_WAIT_SECONDS: u64 = 60 * 60;
const DEFAULT_TAIL_LINES: usize = 80;
const DEFAULT_WAIT_PREVIEW_LINES: usize = 40;
const MAX_OUTPUT_BYTES: usize = 50_000;

pub struct BgTool;

impl BgTool {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Deserialize)]
struct BgInput {
    /// Action to perform: list, status, output, tail, cancel, cleanup, watch, delivery, subscribe, wait
    #[serde(default)]
    action: Option<String>,
    /// Short display label describing why this tool call is being made.
    #[serde(deserialize_with = "deserialize_intent")]
    intent: String,
    /// Task ID (for single-task actions)
    #[serde(default)]
    task_id: Option<String>,
    /// Task IDs (for multi-task wait/status/output where supported)
    #[serde(default)]
    task_ids: Option<Vec<String>>,
    /// Use the latest matching task when task_id is omitted
    #[serde(default)]
    latest: Option<bool>,
    /// Restrict implicit selection/listing to this session. Defaults to false for list and true for implicit selection.
    #[serde(default)]
    session_only: Option<bool>,
    /// Status filter, either a string or array of strings: running/completed/failed/superseded/terminal/all
    #[serde(default)]
    status_filter: Option<Value>,
    /// Max age in hours for cleanup (default: 24)
    #[serde(default)]
    max_age_hours: Option<u64>,
    /// Dry-run cleanup without deleting files
    #[serde(default)]
    dry_run: Option<bool>,
    /// Whether to notify on completion when using watch/delivery (default: true)
    #[serde(default)]
    notify: Option<bool>,
    /// Whether to wake on completion when using watch/delivery (default: notify)
    #[serde(default)]
    wake: Option<bool>,
    /// For watch/delivery: also arm a stall watchdog that wakes the agent after
    /// this many seconds with no new output or progress (resets on activity)
    #[serde(default)]
    stall_wake_seconds: Option<u64>,
    /// Max seconds to block when using wait (default: 60, capped at 3600)
    #[serde(default)]
    max_wait_seconds: Option<u64>,
    /// Whether wait should return on progress/checkpoint events (default: true)
    #[serde(default)]
    return_on_progress: Option<bool>,
    /// Multi-task wait mode: any, all, first_failure
    #[serde(default)]
    wait_mode: Option<String>,
    /// Tail only the last N lines for output/tail and wait previews
    #[serde(default)]
    tail_lines: Option<usize>,
    /// Alias for tail_lines
    #[serde(default)]
    lines: Option<usize>,
    /// Include an output preview when wait returns; failed tasks preview by default
    #[serde(default)]
    include_output_preview: Option<bool>,
    /// Optional grace period for detached cancellation before SIGKILL
    #[serde(default)]
    graceful_timeout_ms: Option<u64>,
}

fn deserialize_intent<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<String, D::Error> {
    let intent = String::deserialize(deserializer)?;
    if intent.trim().is_empty() {
        return Err(serde::de::Error::custom(
            "bg intent must be a nonblank string",
        ));
    }
    Ok(intent)
}

fn infer_action_from_intent(intent: Option<&str>) -> Option<&'static str> {
    let intent = intent?.trim().to_ascii_lowercase();
    if intent.is_empty() {
        return None;
    }

    if intent.contains("wait") || intent.contains("await") {
        Some("wait")
    } else if intent.contains("tail") {
        Some("tail")
    } else if intent.contains("output") || intent.contains("log") {
        Some("output")
    } else if intent.contains("status") || intent.contains("progress") || intent.contains("check") {
        Some("status")
    } else if intent.contains("cancel") || intent.contains("stop") {
        Some("cancel")
    } else if intent.contains("clean") {
        Some("cleanup")
    } else if intent.contains("list") || intent.contains("show") {
        Some("list")
    } else {
        None
    }
}

fn resolve_action(params: &BgInput) -> Result<String> {
    if let Some(action) = params
        .action
        .as_deref()
        .map(str::trim)
        .filter(|action| !action.is_empty())
    {
        return Ok(action.to_ascii_lowercase());
    }

    if let Some(action) = infer_action_from_intent(Some(&params.intent)) {
        return Ok(action.to_string());
    }

    Err(anyhow::anyhow!(
        "Missing required bg action. Use one of: list, status, output, tail, cancel, cleanup, delivery, wait. For example: bg action=\"wait\"."
    ))
}

fn status_label(status: &BackgroundTaskStatus) -> &'static str {
    match status {
        BackgroundTaskStatus::Running => "running",
        BackgroundTaskStatus::Completed => "completed",
        BackgroundTaskStatus::Superseded => "superseded",
        BackgroundTaskStatus::Failed => "failed",
    }
}

#[path = "bg_delivery.rs"]
mod delivery;
use delivery::{DeliveryHold, finish_wait_result, is_success, is_terminal};

fn parse_status_filter(value: Option<&Value>) -> HashSet<&'static str> {
    let mut set = HashSet::new();
    let Some(value) = value else {
        return set;
    };

    let mut add = |raw: &str| match raw.to_ascii_lowercase().as_str() {
        "running" => {
            set.insert("running");
        }
        "completed" | "success" | "succeeded" => {
            set.insert("completed");
        }
        "failed" | "failure" | "error" => {
            set.insert("failed");
        }
        "superseded" => {
            set.insert("superseded");
        }
        "terminal" | "finished" | "done" => {
            set.insert("completed");
            set.insert("failed");
            set.insert("superseded");
        }
        "all" | "any" => {}
        _ => {}
    };

    match value {
        Value::String(s) => add(s),
        Value::Array(items) => {
            for item in items {
                if let Some(s) = item.as_str() {
                    add(s);
                }
            }
        }
        _ => {}
    }

    set
}

fn task_matches_filter(task: &background::TaskStatusFile, filter: &HashSet<&str>) -> bool {
    filter.is_empty() || filter.contains(status_label(&task.status))
}

fn task_metadata(
    manager: &background::BackgroundTaskManager,
    task: &background::TaskStatusFile,
) -> Value {
    json!({
        "task_id": task.task_id,
        "display_name": task.display_name,
        "tool_name": task.tool_name,
        "status": status_label(&task.status),
        "is_terminal": is_terminal(&task.status),
        "is_success": is_success(&task.status, task.exit_code),
        "exit_code": task.exit_code,
        "error": task.error,
        "session_id": task.session_id,
        "started_at": task.started_at,
        "completed_at": task.completed_at,
        "duration_secs": task.duration_secs,
        "notify": task.notify,
        "wake": task.wake,
        "pid": task.pid,
        "detached": task.detached,
        "progress": task.progress,
        "event_history": task.event_history,
        "output_file": manager.output_path_for(&task.task_id).to_string_lossy(),
        "status_file": manager.status_path_for(&task.task_id).to_string_lossy(),
    })
}

fn format_task_details(task: &background::TaskStatusFile) -> String {
    let mut output = format!(
        "Task: {}\n\
         Name: {}\n\
         Tool: {}\n\
         Status: {}\n\
         Session: {}\n\
         Started: {}\n",
        task.task_id,
        crate::message::background_task_display_label(
            &task.tool_name,
            task.display_name.as_deref()
        ),
        task.tool_name,
        status_label(&task.status),
        task.session_id,
        task.started_at,
    );

    if let Some(completed) = task.completed_at.as_ref() {
        output.push_str(&format!("Completed: {}\n", completed));
    }
    if let Some(duration) = task.duration_secs {
        output.push_str(&format!("Duration: {:.2}s\n", duration));
    }
    if let Some(exit_code) = task.exit_code {
        output.push_str(&format!("Exit code: {}\n", exit_code));
    }
    if let Some(progress) = task.progress.as_ref() {
        output.push_str(&format!(
            "Progress: {}\n",
            crate::background::format_progress_display(progress, 18)
        ));
        output.push_str(&format!("Progress updated: {}\n", progress.updated_at));
    }
    output.push_str(&format!("Notify: {}\n", task.notify));
    output.push_str(&format!("Wake: {}\n", task.wake));
    if let Some(error) = task.error.as_ref() {
        output.push_str(&format!("Error: {}\n", error));
    }

    if !task.event_history.is_empty() {
        output.push_str("Recent events:\n");
        let start = task.event_history.len().saturating_sub(5);
        for event in &task.event_history[start..] {
            let message = event
                .message
                .as_deref()
                .filter(|message| !message.is_empty())
                .map(|message| format!(" · {}", crate::util::truncate_str(message, 80)))
                .unwrap_or_default();
            output.push_str(&format!(
                "- {:?} · {}{}\n",
                event.kind, event.timestamp, message
            ));
        }
    }

    output
}

fn tail_lines(output: &str, lines: usize) -> String {
    if lines == 0 {
        return String::new();
    }
    let collected: Vec<&str> = output.lines().rev().take(lines).collect();
    collected.into_iter().rev().collect::<Vec<_>>().join("\n")
}

fn output_preview(output: &str, tail: Option<usize>) -> (String, bool) {
    if let Some(lines) = tail {
        let tailed = tail_lines(output, lines);
        let truncated = tailed.len() < output.len();
        return (tailed, truncated);
    }

    if output.len() > MAX_OUTPUT_BYTES {
        (
            format!(
                "{}...\n\n(Output truncated. Use `read` tool on the output file for full content, or `bg action=\"tail\"` for recent lines.)",
                crate::util::truncate_str(output, MAX_OUTPUT_BYTES)
            ),
            true,
        )
    } else {
        (output.to_string(), false)
    }
}

async fn filtered_tasks(
    manager: &background::BackgroundTaskManager,
    ctx: &ToolContext,
    params: &BgInput,
    default_session_only: bool,
) -> Vec<background::TaskStatusFile> {
    let mut tasks = manager.list().await;
    let session_only = params.session_only.unwrap_or(default_session_only);
    let filter = parse_status_filter(params.status_filter.as_ref());
    tasks.retain(|task| {
        (!session_only || task.session_id == ctx.session_id) && task_matches_filter(task, &filter)
    });
    tasks
}

async fn resolve_task_ids(
    manager: &background::BackgroundTaskManager,
    ctx: &ToolContext,
    params: &BgInput,
    action: &str,
    allow_multiple: bool,
) -> Result<Vec<String>> {
    let task_ids = params.task_ids.as_deref().unwrap_or(&[]);
    if !task_ids.is_empty() {
        if !allow_multiple && task_ids.len() > 1 {
            return Err(anyhow::anyhow!(
                "action '{}' accepts only one task_id; got {} task_ids",
                action,
                task_ids.len()
            ));
        }
        return Ok(task_ids.to_vec());
    }
    if let Some(task_id) = params.task_id.clone() {
        return Ok(vec![task_id]);
    }

    let mut tasks = filtered_tasks(manager, ctx, params, true).await;
    if params.latest.unwrap_or(false) {
        return tasks
            .first()
            .map(|task| vec![task.task_id.clone()])
            .ok_or_else(|| anyhow::anyhow!("No matching background tasks found for latest=true"));
    }

    tasks.retain(|task| task.status == BackgroundTaskStatus::Running);
    match tasks.as_slice() {
        [task] => Ok(vec![task.task_id.clone()]),
        [] => Err(anyhow::anyhow!(
            "task_id is required for {} action unless exactly one matching running task exists in this session. Try `bg action=\"list\" status_filter=\"running\" session_only=true` or pass latest=true.",
            action
        )),
        _ => Err(anyhow::anyhow!(
            "Multiple matching running tasks found; pass task_id, task_ids, or latest=true. Matching task IDs: {}",
            tasks
                .iter()
                .map(|task| task.task_id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

mod actions;
mod wait;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "bg_delivery_tests.rs"]
mod delivery_tests;
