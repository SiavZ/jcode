// Purpose: Parse saved todo cards and todo tool output, and count their todos.
// Invariants: Accept old array cards, saved status aliases and timestamp-only headers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload_cache.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages.rs
use super::*;

/// Only currently running, session-validated dependencies enter this snapshot.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TodoCardBackgroundTask {
    pub task_id: String,
    pub label: String,
    pub percent: Option<f32>,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
pub(super) struct TodoCardPayload {
    pub(super) todos: Vec<crate::todo::TodoItem>,
    pub(super) plan: crate::todo::TodoPlan,
    pub(super) goals: Vec<crate::todo::TodoGoal>,
    /// Swarm workers referenced by `TodoItem::assigned_to`.
    pub(super) agents: Vec<TodoCardAgent>,
    pub(super) background_tasks: Vec<TodoCardBackgroundTask>,
}

impl TodoCardPayload {
    pub(super) fn parse(content: &str) -> Option<Self> {
        // Dispatch by JSON shape rather than buffering every field in serde's
        // untagged-enum intermediate representation. Old cards are arrays.
        if content.trim_start().starts_with('[') {
            return Some(Self {
                todos: serde_json::from_str(content).ok()?,
                ..Self::default()
            });
        }
        serde_json::from_str(content).ok()
    }
}

pub(super) struct ParsedTodoToolOutput {
    pub(super) todos: Vec<crate::todo::TodoItem>,
    pub(super) plan: crate::todo::TodoPlan,
    pub(super) goals: Vec<crate::todo::TodoGoal>,
    pub(super) plan_update: Option<crate::todo::TodoPlanChange>,
    pub(super) goal_updates: Vec<crate::todo::TodoGoalChange>,
}

pub(super) fn parse_todo_tool_output(content: &str) -> Option<ParsedTodoToolOutput> {
    // Remote display and timestamp injection can decorate tool results before
    // they reach this renderer. Keep that transport metadata outside the
    // structured payload parser so a valid todo result still renders as a card.
    let content = strip_todo_tool_output_headers(content);
    let mut todo_stream =
        serde_json::Deserializer::from_str(content).into_iter::<Vec<crate::todo::TodoItem>>();
    let todos = todo_stream.next()?.ok()?;
    let mut remainder = content.get(todo_stream.byte_offset()..)?.trim_start();
    let plan = if let Some(plan_json) = remainder.strip_prefix("Plan:") {
        let mut plan_stream = serde_json::Deserializer::from_str(plan_json.trim_start())
            .into_iter::<crate::todo::TodoPlan>();
        let plan = plan_stream.next().and_then(Result::ok).unwrap_or_default();
        remainder = plan_json
            .trim_start()
            .get(plan_stream.byte_offset()..)
            .unwrap_or_default()
            .trim_start();
        plan
    } else {
        crate::todo::TodoPlan::default()
    };
    let goals = if let Some(goal_json) = remainder.strip_prefix("Goals:") {
        let mut goal_stream = serde_json::Deserializer::from_str(goal_json.trim_start())
            .into_iter::<Vec<crate::todo::TodoGoal>>();
        let goals = goal_stream.next().and_then(Result::ok).unwrap_or_default();
        remainder = goal_json
            .trim_start()
            .get(goal_stream.byte_offset()..)
            .unwrap_or_default()
            .trim_start();
        goals
    } else {
        Vec::new()
    };
    let plan_update = if let Some(update_json) = remainder.strip_prefix("Plan updates:") {
        let mut update_stream = serde_json::Deserializer::from_str(update_json.trim_start())
            .into_iter::<crate::todo::TodoPlanChange>();
        let update = update_stream.next().and_then(Result::ok);
        remainder = update_json
            .trim_start()
            .get(update_stream.byte_offset()..)
            .unwrap_or_default()
            .trim_start();
        update
    } else {
        None
    };
    let goal_updates = if let Some(update_json) = remainder.strip_prefix("Goal updates:") {
        let mut update_stream = serde_json::Deserializer::from_str(update_json.trim_start())
            .into_iter::<Vec<crate::todo::TodoGoalChange>>();
        update_stream
            .next()
            .and_then(Result::ok)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Some(ParsedTodoToolOutput {
        todos,
        plan,
        goals,
        plan_update,
        goal_updates,
    })
}

pub(crate) fn strip_todo_tool_output_headers(content: &str) -> &str {
    let mut content = content.trim_start();
    // Remote clients prefix outputs with the tool name, while restored history
    // may independently prefix timing metadata. Accept either order without
    // weakening the JSON shape that follows.
    for _ in 0..3 {
        if let Some(rest) = strip_todo_tool_name_header(content) {
            content = rest;
            continue;
        }
        let rest = strip_tool_result_timestamp_header(content);
        if rest.len() < content.len() {
            content = rest;
            continue;
        }
        break;
    }
    content
}

fn strip_todo_tool_name_header(content: &str) -> Option<&str> {
    let after_open = content.strip_prefix('[')?;
    let header_end = after_open.find(']')?;
    let name = after_open[..header_end].trim();
    (tools_ui::canonical_tool_name(name) == "todo")
        .then(|| after_open[header_end + 1..].trim_start())
}

fn strip_tool_result_timestamp_header(content: &str) -> &str {
    let trimmed = content.trim_start();
    let Some(after_open) = trimmed.strip_prefix('[') else {
        return content;
    };
    let Some(header_end) = after_open.find(']') else {
        return content;
    };
    let header = &after_open[..header_end];
    let is_timing_header = header.starts_with("tool timing:");
    let is_timestamp_header = chrono::DateTime::parse_from_rfc3339(header).is_ok();
    if !is_timing_header && !is_timestamp_header {
        return content;
    }
    after_open[header_end + 1..].trim_start()
}

pub(crate) fn todo_payload_counts(content: &str) -> Option<(usize, usize)> {
    cached_todo_payload(content).map(|payload| todo_counts(&payload.todos))
}

pub(super) fn todo_counts(todos: &[crate::todo::TodoItem]) -> (usize, usize) {
    (
        todos
            .iter()
            .filter(|todo| crate::todo::todo_status_is_completed(&todo.status))
            .count(),
        todos.len(),
    )
}
