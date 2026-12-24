// Purpose: Describe swarm, background task and self-development calls.
// Invariants: Infer an action from the intent text only if the call has no action field.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tools/summary_agents.rs
// ├── crates/jcode-base/src/message.rs
// └── crates/jcode-tui/src/tui/ui_tools/truncation.rs
use super::truncation::{
    truncate_end_display, truncate_identifier_display, truncate_path_display,
    truncate_query_display,
};
use crate::message::ToolCall;

fn infer_bg_action_from_intent_for_display(intent: Option<&str>) -> Option<&'static str> {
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

fn infer_selfdev_action_from_display_text(text: Option<&str>) -> Option<&'static str> {
    let text = text?.trim().to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }

    if text.contains("build-reload") || text.contains("build_reload") {
        Some("build-reload")
    } else if text.contains("reload") || text.contains("restart") {
        Some("reload")
    } else if text.contains("build") || text.contains("compile") {
        Some("build")
    } else if text.contains("test") || text.contains("check") || text.contains("validate") {
        Some("test")
    } else if text.contains("cancel") || text.contains("stop") {
        Some("cancel-build")
    } else if text.contains("status") || text.contains("queue") || text.contains("progress") {
        Some("status")
    } else if text.contains("socket") {
        Some("socket-info")
    } else if text.contains("enter") {
        Some("enter")
    } else {
        None
    }
}

fn truncate_swarm_text(value: &str, max_width: usize) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    truncate_query_display(trimmed, max_width)
}

pub(super) fn summarize_swarm_tool_action(
    tool: &ToolCall,
    bounded: &dyn Fn(usize) -> usize,
) -> String {
    let action = tool
        .input
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("swarm");
    let target = tool
        .input
        .get("to_session")
        .or_else(|| tool.input.get("target_session"))
        .or_else(|| tool.input.get("channel"))
        .and_then(|v| v.as_str())
        .map(|value| truncate_identifier_display(value, bounded(24)));
    let prompt = tool
        .input
        .get("prompt")
        .or_else(|| tool.input.get("message"))
        .and_then(|v| v.as_str())
        .map(|value| truncate_swarm_text(value, bounded(34)));

    let summary = match action {
        "spawn" => {
            if let Some(prompt) = prompt.as_deref().filter(|value| !value.is_empty()) {
                format!("spawn '{}'", prompt)
            } else if let Some(dir) = tool.input.get("working_dir").and_then(|v| v.as_str()) {
                format!("spawn in {}", truncate_path_display(dir, bounded(28)))
            } else {
                "spawn".to_string()
            }
        }
        "dm" | "message" => {
            let base = target
                .as_deref()
                .map(|target| format!("{} → {}", action, target))
                .unwrap_or_else(|| action.to_string());
            if let Some(prompt) = prompt.as_deref().filter(|value| !value.is_empty()) {
                format!("{} '{}'", base, prompt)
            } else {
                base
            }
        }
        "channel" | "broadcast" => {
            let base = target
                .as_deref()
                .map(|target| format!("{} {}", action, target))
                .unwrap_or_else(|| action.to_string());
            if let Some(prompt) = prompt.as_deref().filter(|value| !value.is_empty()) {
                format!("{} '{}'", base, prompt)
            } else {
                base
            }
        }
        "summary" | "read_context" | "stop" | "approve_plan" | "reject_plan" | "assign_task"
        | "assign_next" | "fill_slots" | "assign_role" | "await_members" | "start" | "wake"
        | "resume" | "retry" | "reassign" | "replace" | "salvage" => target
            .as_deref()
            .map(|target| format!("{} {}", action, target))
            .unwrap_or_else(|| action.to_string()),
        _ => target
            .as_deref()
            .map(|target| format!("{} {}", action, target))
            .unwrap_or_else(|| action.to_string()),
    };

    truncate_end_display(summary.as_str(), bounded(42))
}

pub(super) fn selfdev_summary(tool: &ToolCall) -> String {
    let action = tool
        .input
        .get("action")
        .and_then(|v| v.as_str())
        .or_else(|| {
            infer_selfdev_action_from_display_text(
                tool.intent
                    .as_deref()
                    .or_else(|| tool.input.get("intent").and_then(|value| value.as_str()))
                    .or_else(|| tool.input.get("reason").and_then(|value| value.as_str()))
                    .or_else(|| tool.input.get("context").and_then(|value| value.as_str())),
            )
        })
        .unwrap_or("selfdev");
    action.to_string()
}

pub(super) fn bg_summary(tool: &ToolCall, max_width: Option<usize>) -> String {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);
    let action = tool
        .input
        .get("action")
        .and_then(|v| v.as_str())
        .or_else(|| {
            infer_bg_action_from_intent_for_display(
                tool.intent
                    .as_deref()
                    .or_else(|| tool.input.get("intent").and_then(|value| value.as_str())),
            )
        })
        .unwrap_or("bg");
    let task_id = tool.input.get("task_id").and_then(|v| v.as_str());
    if let Some(id) = task_id {
        format!(
            "{} {}",
            action,
            truncate_identifier_display(id, bounded(20))
        )
    } else {
        action.to_string()
    }
}
