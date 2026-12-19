// Purpose: Render the session todo list as side panel markdown with progress counts, goal delivery state and status sections sorted by priority.
// Invariants: At most eight todos are listed with a hidden count, and a todo needing user login shows its reason instead of its status badge.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/todos_view/markdown.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-task-types/src/todo.rs
// └── crates/jcode-todo-policy/src/quality.rs
use super::*;

pub(super) fn build_todos_view_markdown(
    _session_id: Option<&str>,
    todos: &[TodoItem],
    _plan: &crate::todo::TodoPlan,
    goals: &[crate::todo::TodoGoal],
) -> String {
    if todos.is_empty() {
        return "# Todos\n\nNo todos saved yet for this session.\n".to_string();
    }

    let total = todos.len();
    let completed = todos
        .iter()
        .filter(|todo| todo.status == "completed")
        .count();
    let in_progress = todos
        .iter()
        .filter(|todo| todo.status == "in_progress")
        .count();
    let pending = todos.iter().filter(|todo| todo.status == "pending").count();
    let cancelled = todos
        .iter()
        .filter(|todo| todo.status == "cancelled")
        .count();
    let blocked = todos
        .iter()
        .filter(|todo| todo.status != "completed" && !todo.blocked_by.is_empty())
        .count();
    let percent = ((completed as f64 / total as f64) * 100.0).round() as u64;
    let mut markdown = format!(
        "# Todos\n\n**{}/{} completed** ({}%) · {} doing · {} pending · {} blocked{}\n",
        completed,
        total,
        percent,
        in_progress,
        pending,
        blocked,
        if cancelled > 0 {
            format!(" · {cancelled} cancelled")
        } else {
            String::new()
        },
    );

    for goal in goals {
        let mut states = Vec::new();
        if let Some(state) = goal.delivery_state {
            states.push(format!("Delivery {}", state.as_str()));
        }
        if !states.is_empty() {
            let group = goal.group.as_deref().unwrap_or("Goal");
            markdown.push_str(&format!("\n{group}: {}\n", states.join(" · ")));
        }
    }

    let sections = [
        ("in_progress", "In progress"),
        ("pending", "Pending"),
        ("completed", "Completed"),
        ("cancelled", "Cancelled"),
    ];
    const MAX_VISIBLE_TODOS: usize = 8;
    let mut visible = 0;
    for (status, heading) in sections {
        let items = sorted_todos_for_status(todos, status);
        if items.is_empty() {
            continue;
        }
        markdown.push_str(&format!("\n## {}\n\n", heading));
        for todo in items {
            if visible == MAX_VISIBLE_TODOS {
                break;
            }
            markdown.push_str(&format_todo_compact_markdown(todo));
            visible += 1;
        }
        if visible == MAX_VISIBLE_TODOS {
            break;
        }
    }

    let hidden = total.saturating_sub(visible);
    if hidden > 0 {
        markdown.push_str(&format!("\n_… and {hidden} more._\n"));
    }
    markdown.push_str("\nUse `/todos` for full details.\n");

    markdown
}

pub(super) fn format_todo_compact_markdown(todo: &TodoItem) -> String {
    let group = todo
        .group
        .as_deref()
        .map(str::trim)
        .filter(|group| !group.is_empty())
        .map(|group| format!(" _({group})_"))
        .unwrap_or_default();
    let blocker_detail = if crate::todo::todo_requires_user_auth(todo) {
        match todo.requires_user_auth.as_ref() {
            Some(blocker) => format!("\n  ✋ **Needs your login**: {}\n", blocker.reason),
            None => {
                crate::logging::warn("Todo requires user authorization without a reason");
                String::new()
            }
        }
    } else {
        String::new()
    };
    format!(
        "- {} {}{group}{blocker_detail}\n",
        if crate::todo::todo_requires_user_auth(todo) {
            "✋"
        } else {
            status_badge(&todo.status, !todo.blocked_by.is_empty())
        },
        todo.content
    )
}

fn sorted_todos_for_status<'a>(todos: &'a [TodoItem], status: &str) -> Vec<&'a TodoItem> {
    let mut items: Vec<&TodoItem> = todos.iter().filter(|todo| todo.status == status).collect();
    items.sort_by(|a, b| {
        priority_rank(&a.priority)
            .cmp(&priority_rank(&b.priority))
            .then_with(|| a.content.cmp(&b.content))
            .then_with(|| a.id.cmp(&b.id))
    });
    items
}

fn status_badge(status: &str, blocked: bool) -> &'static str {
    if blocked && !matches!(status, "completed" | "cancelled") {
        return "[blocked]";
    }
    match status {
        "completed" => "[done]",
        "in_progress" => "[doing]",
        "cancelled" => "[x]",
        _ => "[todo]",
    }
}

fn priority_rank(priority: &str) -> u8 {
    match priority {
        "high" => 0,
        "medium" => 1,
        _ => 2,
    }
}

pub(super) fn todos_view_placeholder_markdown() -> String {
    "# Todos\n\nWaiting for a session todo list.\n".to_string()
}
