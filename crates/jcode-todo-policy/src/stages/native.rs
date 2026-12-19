// Purpose: Reconcile full backend TodoWrite lists with seeded Jcode items and close unmirrored work.
// Invariants: Replace prior native mirrors while retaining seeded items. Leave native entries alone during local completion.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/stages/native.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/stages/native.rs
// └── crates/jcode-todo-policy/src/stages.rs
use jcode_task_types::TodoItem;

/// Id prefix of todos mirrored from a backend's own todo tool (Claude Code's
/// TodoWrite). Every other item is jcode-owned, such as a seeded lane task.
pub const NATIVE_TODO_ID_PREFIX: &str = "todowrite-";

fn is_native_mirror(todo: &TodoItem) -> bool {
    todo.id.starts_with(NATIVE_TODO_ID_PREFIX)
}

/// Mirror a full-list native todo write (`{"todos":[{content,status}]}`) into
/// a jcode list. jcode-owned items stay and take the status of a same-named
/// entry; earlier mirrored items are replaced by the new list. `None` when the
/// input is not a todo list or nothing changed.
pub fn merge_native_todo_write(
    current: &[TodoItem],
    input: &serde_json::Value,
) -> Option<Vec<TodoItem>> {
    let mut merged: Vec<TodoItem> = current
        .iter()
        .filter(|todo| !is_native_mirror(todo))
        .cloned()
        .collect();
    for entry in input.get("todos")?.as_array()? {
        let Some(content) = entry
            .get("content")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|content| !content.is_empty())
        else {
            continue;
        };
        let status = entry
            .get("status")
            .and_then(serde_json::Value::as_str)
            .filter(|status| matches!(*status, "in_progress" | "completed"))
            .unwrap_or("pending");
        if let Some(todo) = merged.iter_mut().find(|todo| todo.content == content) {
            todo.status = status.to_string();
            continue;
        }
        let mut todo = current
            .iter()
            .find(|todo| is_native_mirror(todo) && todo.content == content)
            .cloned()
            .unwrap_or_else(|| {
                let mut n = 1usize;
                while current
                    .iter()
                    .chain(&merged)
                    .any(|todo| todo.id == format!("{NATIVE_TODO_ID_PREFIX}{n}"))
                {
                    n += 1;
                }
                TodoItem {
                    id: format!("{NATIVE_TODO_ID_PREFIX}{n}"),
                    content: content.to_string(),
                    priority: "medium".to_string(),
                    ..Default::default()
                }
            });
        todo.status = status.to_string();
        merged.push(todo);
    }
    (merged != current).then_some(merged)
}

/// Complete the open jcode-owned items, which a backend without jcode's `todo`
/// tool cannot see. Mirrored items keep the backend's own status.
pub fn complete_unmirrored(todos: &mut [TodoItem]) -> bool {
    let mut changed = false;
    for todo in todos
        .iter_mut()
        .filter(|todo| !is_native_mirror(todo) && crate::is_incomplete_todo(todo))
    {
        todo.status = "completed".to_string();
        changed = true;
    }
    changed
}

#[cfg(test)]
mod native_mirror_tests {
    use super::*;
    use serde_json::json;

    fn seeded() -> TodoItem {
        TodoItem {
            id: "lane-1".into(),
            content: "Write docs".into(),
            status: "pending".into(),
            priority: "high".into(),
            group: Some("docs".into()),
            stage: Some(1),
            ..Default::default()
        }
    }

    #[test]
    fn mirror_keeps_seeded_items_and_replaces_earlier_mirrors() {
        let first = merge_native_todo_write(
            &[seeded()],
            &json!({"todos":[{"content":"Read code","status":"completed","activeForm":"x"},
                             {"content":"Edit README","status":"in_progress"}]}),
        )
        .unwrap();
        let ids: Vec<_> = first
            .iter()
            .map(|t| (t.id.as_str(), t.status.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                ("lane-1", "pending"),
                ("todowrite-1", "completed"),
                ("todowrite-2", "in_progress")
            ]
        );
        // A later write drops what it no longer lists, keeps ids of what it
        // still lists, and closes the seeded task when it names it.
        let second = merge_native_todo_write(
            &first,
            &json!({"todos":[{"content":"Edit README","status":"completed"},
                             {"content":"Write docs","status":"completed"}]}),
        )
        .unwrap();
        let ids: Vec<_> = second
            .iter()
            .map(|t| (t.id.as_str(), t.status.as_str()))
            .collect();
        assert_eq!(ids, [("lane-1", "completed"), ("todowrite-2", "completed")]);
        assert_eq!(second[0].group.as_deref(), Some("docs"));
        assert_eq!(
            merge_native_todo_write(
                &second,
                &json!({"todos":[
            {"content":"Edit README","status":"completed"},
            {"content":"Write docs","status":"completed"}]})
            ),
            None
        );
        assert_eq!(merge_native_todo_write(&second, &json!({"plan":"x"})), None);
    }

    #[test]
    fn closing_touches_only_jcode_owned_open_items() {
        let mut todos = merge_native_todo_write(
            &[seeded()],
            &json!({"todos":[{"content":"Edit README","status":"pending"}]}),
        )
        .unwrap();
        assert!(complete_unmirrored(&mut todos));
        assert_eq!(todos[0].status, "completed");
        assert_eq!(todos[1].status, "pending");
        assert!(!complete_unmirrored(&mut todos));
    }
}
