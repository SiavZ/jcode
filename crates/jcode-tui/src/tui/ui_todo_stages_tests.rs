// Purpose: Declare the todo stage tests and their shared todo and worker fixtures.
// Invariants: Hold no tests, so each group stays in its own file.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_todo_lane_display_tests.rs
// ├── crates/jcode-tui/src/tui/ui_todo_lane_status_tests.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages/agents.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests/blockers.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests/lanes.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests/layout_and_prerequisites.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests/live_status.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests/phases.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests_additional_tests.rs
// └── crates/jcode-tui/src/tui/ui_todo_worker_heading_tests.rs
use super::*;
use crate::todo::TodoItem;

#[path = "ui_todo_stages_tests/live_status.rs"]
mod live_status;

#[path = "ui_todo_stages_tests/blockers.rs"]
mod blockers;

#[path = "ui_todo_stages_tests/lanes.rs"]
mod lanes;

#[path = "ui_todo_stages_tests/phases.rs"]
mod phases;

#[path = "ui_todo_stages_tests/layout_and_prerequisites.rs"]
mod layout_and_prerequisites;

fn todo(id: &str, content: &str, status: &str, stage: Option<u32>) -> TodoItem {
    TodoItem {
        id: id.to_string(),
        content: content.to_string(),
        status: status.to_string(),
        priority: "high".to_string(),
        stage,
        ..Default::default()
    }
}

fn assigned(mut item: TodoItem, who: &str) -> TodoItem {
    item.assigned_to = Some(who.to_string());
    item
}

fn agent(name: &str, status: &str, activity: Option<&str>, age: Option<u64>) -> TodoCardAgent {
    TodoCardAgent {
        session_id: format!("session_{name}_1700000000"),
        gateway_icon: None,
        live_status: None,
        name: Some(name.to_string()),
        status: status.to_string(),
        activity: activity.map(str::to_string),
        age_secs: age,
        activity_age_secs: age,
        todo_statuses: Vec::new(),
        shortcut: None,
        wait_reason: None,
        wait_age_secs: None,
    }
}

fn render(todos: &[TodoItem], agents: &[TodoCardAgent], width: u16) -> Vec<String> {
    crate::tui::markdown::set_center_code_blocks(false);
    let mut payload = serde_json::json!({ "todos": todos, "plan": {}, "goals": [] });
    if !agents.is_empty() {
        payload["agents"] = serde_json::to_value(agents).unwrap();
    }
    let msg = DisplayMessage::todos(payload.to_string());
    render_pinned_todos_message(&msg, width, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

fn assert_fits(rows: &[String], width: u16) {
    for row in rows {
        assert!(
            row.width() <= width as usize,
            "row exceeds {width} cells ({}): {row:?}",
            row.width()
        );
    }
}

fn laned(id: &str, status: &str, stage: u32, group: &str) -> TodoItem {
    let mut item = todo(id, id, status, Some(stage));
    item.group = Some(group.to_string());
    item
}

fn grid_todos() -> Vec<TodoItem> {
    vec![
        laned("Extract lexer", "completed", 1, "parser"),
        laned("Update callers", "in_progress", 1, "parser"),
        laned("Add lexer tests", "pending", 1, "parser"),
        laned("Rename rails", "completed", 1, "ui"),
        laned("Draw lane headers", "completed", 1, "ui"),
        laned("Update tool desc", "completed", 1, "docs"),
        laned("Wire lanes into plan", "pending", 2, "integration"),
        laned("End-to-end swarm test", "pending", 2, "integration"),
        laned("Build and commit", "pending", 2, "release"),
    ]
}

fn live_lane_todos() -> Vec<TodoItem> {
    let mut todos = grid_todos();
    todos[1].assigned_to = Some("fox".into()); // parser: in progress
    todos[3].assigned_to = Some("sheep".into()); // ui: all done
    todos
}

#[path = "ui_todo_worker_heading_tests.rs"]
mod worker_headings;

#[path = "ui_todo_lane_display_tests.rs"]
mod lane_display;

#[path = "ui_todo_stages_tests_additional_tests.rs"]
mod additional_self_owned_todos_have_amber_pips_and_you_badges;

#[path = "ui_todo_lane_status_tests.rs"]
mod lane_status;
