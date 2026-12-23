// Purpose: Seed and merge worker lanes and choose a phase and unique task names for spawned work.
// Invariants: Preserve coordinator lane identity and prerequisites and strip session-local dependency state from mirrored items.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/lane_dependency_tests.rs
// ├── crates/jcode-todo-policy/src/stages/lane_sync_tests.rs
// ├── crates/jcode-todo-policy/src/stages/layout.rs
// ├── crates/jcode-todo-policy/src/stages/native.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
// ├── crates/jcode-app-core/src/tool/todo/patch.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/lane_sync_tests.rs
// ├── crates/jcode-todo-policy/src/lane_dependency_tests.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/stages/lane_sync_tests.rs
// ├── crates/jcode-todo-policy/src/store.rs
// └── crates/jcode-todo-policy/src/store/tests.rs
//! Stage and lane layout for a todo list, shared by the swarm plan builder and
//! every renderer so execution order and display can never disagree.
//!
//! * Stages run down, in order of first appearance in the list. Every todo
//!   with the same `stage` number joins one stage, wherever it appears.
//! * A todo without a `stage` is a stage of its own, so an unstaged list stays
//!   a plain sequential checklist.
//! * Lanes run across. Inside a stage, todos that share a `group` form one
//!   lane that runs in list order. Different lanes run in parallel. An
//!   ungrouped todo is a lane of its own.

use crate::TodoItem;

#[cfg(test)]
#[path = "lane_dependency_tests.rs"]
mod lane_dependency_tests;

mod layout;
mod native;
pub use layout::*;
pub use native::*;

#[cfg(test)]
mod lane_sync_tests;

/// A swarm lane owned by one worker: the coordinator's todos whose
/// [`lane_id`] is `lane` are mirrored into the worker's own todo list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LaneLink {
    pub coordinator: String,
    pub worker: String,
    pub lane: String,
}

/// Seed (or refresh) a worker's todo list from the coordinator's lane: the
/// worker gets exactly the lane's todos, minus coordinator-only bookkeeping.
pub fn lane_todos_for_worker(coordinator_todos: &[TodoItem], lane: &str) -> Vec<TodoItem> {
    coordinator_todos
        .iter()
        .filter(|todo| lane_id(todo) == lane)
        .map(|todo| TodoItem {
            assigned_to: None,
            lane_owner: None,
            blocked_by: Vec::new(),
            waiting_reason: None,
            waiting_on: Vec::new(),
            ..todo.clone()
        })
        .collect()
}

/// Pin worker-authored todos to their assigned coordinator lane before local
/// persistence. Only lane identity changes: task edits and session-local
/// bookkeeping stay with the worker. A missing lane leaves the list alone.
pub fn canonicalize_worker_lane(
    coordinator_todos: &[TodoItem],
    link: &LaneLink,
    worker_todos: &[TodoItem],
) -> Vec<TodoItem> {
    let Some(template) = coordinator_todos
        .iter()
        .find(|todo| lane_id(todo) == link.lane)
    else {
        return worker_todos.to_vec();
    };
    worker_todos
        .iter()
        .map(|todo| TodoItem {
            stage: template.stage,
            group: template.group.clone(),
            lane_after: template.lane_after.clone(),
            // Inside a worker's own list the lane is the worker's: it must
            // never re-dispatch it, so ownership stays coordinator-side.
            lane_owner: None,
            ..todo.clone()
        })
        .collect()
}

/// Write a worker's current todo list back over its lane in the coordinator's
/// list. Last save wins: the worker's version replaces the lane wholesale, in
/// place, so items it added, split, reworded, or removed show up for the
/// coordinator. Every returned item is forced into the lane (same stage and
/// group) and tagged with the worker, so a worker can never move work into
/// another lane. Returns `None` when nothing changed.
pub fn merge_worker_lane(
    coordinator_todos: &[TodoItem],
    link: &LaneLink,
    worker_todos: &[TodoItem],
) -> Option<Vec<TodoItem>> {
    let first = coordinator_todos
        .iter()
        .position(|todo| lane_id(todo) == link.lane)?;
    let template = coordinator_todos[first].clone();
    let other_ids: std::collections::HashSet<&str> = coordinator_todos
        .iter()
        .filter(|todo| lane_id(todo) != link.lane)
        .map(|todo| todo.id.as_str())
        .collect();
    let lane: Vec<TodoItem> = worker_todos
        .iter()
        .map(|todo| {
            let mut item = todo.clone();
            item.stage = template.stage;
            item.group = template.group.clone();
            item.lane_after = template.lane_after.clone();
            item.lane_owner = template.lane_owner.clone();
            item.assigned_to = Some(link.worker.clone());
            if other_ids.contains(item.id.as_str()) {
                item.id = format!("{}:{}", link.worker, item.id);
            }
            // Background task IDs belong to the destination session, not the
            // worker. New items get no references from the source session.
            // The reason describes those IDs, so it travels with them.
            (item.waiting_on, item.waiting_reason) = match coordinator_todos
                .iter()
                .find(|old| lane_id(old) == link.lane && old.id == item.id)
            {
                Some(old) => (old.waiting_on.clone(), old.waiting_reason.clone()),
                // A newly introduced worker item cannot inherit another session's waits.
                None => (Vec::new(), None),
            };
            item
        })
        .collect();
    // An ungrouped lane is keyed by its todo id; a worker that renamed or
    // removed it would orphan the link, so keep that single item stable.
    if template.group.is_none() && lane.iter().all(|todo| todo.id != template.id) {
        return None;
    }
    let mut merged = Vec::with_capacity(coordinator_todos.len() + lane.len());
    let mut inserted = false;
    for todo in coordinator_todos {
        if lane_id(todo) == link.lane {
            if !inserted {
                merged.extend(lane.iter().cloned());
                inserted = true;
            }
        } else {
            merged.push(todo.clone());
        }
    }
    (merged != coordinator_todos).then_some(merged)
}

/// Phase a new lane should join when the caller did not choose one: the first
/// phase that still has open work, else the last phase, else `None` (an
/// unstaged list stays unstaged).
pub fn default_phase(todos: &[TodoItem]) -> Option<u32> {
    let refs: Vec<&TodoItem> = todos.iter().collect();
    let stages = stage_layout(&refs);
    let open = |stage: &TodoStage| {
        stage
            .item_indices()
            .any(|i| !matches!(refs[i].status.as_str(), "completed" | "cancelled"))
    };
    stages
        .iter()
        .find(|stage| stage.number.is_some() && open(stage))
        .or_else(|| stages.iter().rev().find(|stage| stage.number.is_some()))
        .and_then(|stage| stage.number)
}

/// Ensure the coordinator's todo list has a lane named `lane` in `phase` for a
/// spawned worker, returning the updated list and the lane id. An existing
/// lane with that group in that phase is adopted as is; otherwise one item is
/// appended, named `title` with `details` as its body. Todo names must be
/// unique within a plan, so a `title` already in use gets a numeric suffix.
/// Every spawned worker therefore owns exactly one lane, and that lane is all
/// it syncs.
pub fn ensure_spawn_lane(
    todos: &[TodoItem],
    lane: &str,
    phase: Option<u32>,
    title: &str,
    details: Option<&str>,
    id_hint: &str,
) -> (Vec<TodoItem>, String) {
    ensure_spawn_lane_with_tasks(todos, lane, phase, title, details, id_hint, &[])
}

/// Like [`ensure_spawn_lane`], but seeds the lane with one ordered todo per
/// entry in `tasks`, so a single spawn can hand a worker a multi-item lane.
/// Tasks already present in the lane (same name) are not duplicated. With no
/// tasks this behaves exactly like [`ensure_spawn_lane`].
pub fn ensure_spawn_lane_with_tasks(
    todos: &[TodoItem],
    lane: &str,
    phase: Option<u32>,
    title: &str,
    details: Option<&str>,
    id_hint: &str,
    tasks: &[String],
) -> (Vec<TodoItem>, String) {
    let tasks: Vec<&str> = tasks
        .iter()
        .map(|task| task.trim())
        .filter(|task| !task.is_empty())
        .collect();
    if !tasks.is_empty() {
        return seed_lane_tasks(todos, lane, phase, details, id_hint, &tasks);
    }
    let lane = lane.trim();
    let phase = phase.or_else(|| default_phase(todos));
    let probe = TodoItem {
        id: id_hint.to_string(),
        group: Some(lane.to_string()),
        stage: phase,
        ..Default::default()
    };
    let id = lane_id(&probe);
    if todos.iter().any(|todo| lane_id(todo) == id) {
        return (todos.to_vec(), id);
    }
    let mut todos = todos.to_vec();
    let title = title.trim();
    let base = if title.is_empty() { lane } else { title };
    let mut content = base.to_string();
    let mut suffix = 2;
    while todos.iter().any(|todo| todo.content == content) {
        content = format!("{base} ({suffix})");
        suffix += 1;
    }
    todos.push(TodoItem {
        id: id_hint.to_string(),
        content,
        status: "pending".to_string(),
        priority: "high".to_string(),
        group: Some(lane.to_string()),
        stage: phase,
        details: details
            .map(str::trim)
            .filter(|details| !details.is_empty())
            .map(str::to_string),
        ..Default::default()
    });
    (todos, id)
}

fn seed_lane_tasks(
    todos: &[TodoItem],
    lane: &str,
    phase: Option<u32>,
    details: Option<&str>,
    id_hint: &str,
    tasks: &[&str],
) -> (Vec<TodoItem>, String) {
    let lane = lane.trim();
    let phase = phase.or_else(|| default_phase(todos));
    let probe = TodoItem {
        id: id_hint.to_string(),
        group: Some(lane.to_string()),
        stage: phase,
        ..Default::default()
    };
    let id = lane_id(&probe);
    let mut todos = todos.to_vec();
    let lane_is_new = !todos.iter().any(|todo| lane_id(todo) == id);
    let details = details
        .map(str::trim)
        .filter(|details| !details.is_empty())
        .map(str::to_string);
    let mut added = 0usize;
    for task in tasks {
        let in_lane = todos
            .iter()
            .any(|todo| lane_id(todo) == id && todo.content == *task);
        if in_lane {
            continue;
        }
        let mut content = task.to_string();
        let mut suffix = 2;
        while todos.iter().any(|todo| todo.content == content) {
            content = format!("{task} ({suffix})");
            suffix += 1;
        }
        let mut item_id = if added == 0 {
            id_hint.to_string()
        } else {
            format!("{id_hint}-{}", added + 1)
        };
        while todos.iter().any(|todo| todo.id == item_id) {
            item_id.push('x');
        }
        todos.push(TodoItem {
            id: item_id,
            content,
            status: "pending".to_string(),
            priority: "high".to_string(),
            group: Some(lane.to_string()),
            stage: phase,
            // The shared context rides on the lane's first new item only.
            details: if lane_is_new && added == 0 {
                details.clone()
            } else {
                None
            },
            ..Default::default()
        });
        added += 1;
    }
    (todos, id)
}

#[cfg(test)]
mod spawn_lane_tests {
    #[test]
    fn spawn_with_tasks_seeds_ordered_multi_item_lane() {
        let todos = vec![item("a", "pending", Some(1), Some("core"))];
        let tasks = vec![
            "Write parser".to_string(),
            " ".to_string(),
            "Test parser".to_string(),
        ];
        let (out, id) =
            ensure_spawn_lane_with_tasks(&todos, "parser", None, "x", Some("ctx"), "s1", &tasks);
        assert_eq!(id, "lane:1:parser");
        let lane: Vec<_> = out
            .iter()
            .filter(|t| t.group.as_deref() == Some("parser"))
            .collect();
        assert_eq!(lane.len(), 2);
        assert_eq!(lane[0].content, "Write parser");
        assert_eq!(lane[0].details.as_deref(), Some("ctx"));
        assert_eq!(lane[1].content, "Test parser");
        assert_eq!(lane[1].id, "s1-2");
        // Re-spawning the same lane adds only new tasks.
        let more = vec!["Test parser".to_string(), "Docs".to_string()];
        let (out2, _) = ensure_spawn_lane_with_tasks(&out, "parser", None, "x", None, "s9", &more);
        assert_eq!(out2.len(), out.len() + 1);
        assert_eq!(out2.last().unwrap().content, "Docs");
    }

    use super::*;

    fn item(id: &str, status: &str, stage: Option<u32>, group: Option<&str>) -> TodoItem {
        TodoItem {
            id: id.into(),
            content: id.into(),
            status: status.into(),
            stage,
            group: group.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn new_lane_joins_the_active_phase_by_default() {
        let todos = vec![
            item("a", "completed", Some(1), Some("x")),
            item("b", "pending", Some(2), Some("y")),
            item("c", "pending", Some(3), Some("z")),
        ];
        let (out, id) = ensure_spawn_lane(&todos, "docs", None, "Write docs", Some("README"), "s1");
        assert_eq!(id, "lane:2:docs");
        let added = out.last().unwrap();
        assert_eq!(added.stage, Some(2));
        assert_eq!(added.group.as_deref(), Some("docs"));
        assert_eq!(added.content, "Write docs");
        assert_eq!(added.details.as_deref(), Some("README"));
    }

    #[test]
    fn explicit_phase_wins_and_existing_lane_is_adopted() {
        let todos = vec![
            item("a", "pending", Some(1), Some("x")),
            item("b", "pending", Some(3), Some("docs")),
        ];
        let (out, id) = ensure_spawn_lane(&todos, "docs", Some(3), "ignored", None, "s1");
        assert_eq!(id, "lane:3:docs");
        assert_eq!(out, todos, "existing lane adopted without new items");
        let (out, id) = ensure_spawn_lane(&todos, "docs", Some(1), "New", None, "s2");
        assert_eq!(id, "lane:1:docs");
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn unstaged_list_gets_an_unstaged_lane() {
        let todos = vec![item("a", "pending", None, None)];
        let (out, id) = ensure_spawn_lane(&todos, "fix", None, "Fix it", None, "s1");
        assert_eq!(id, "lane::fix");
        assert_eq!(out.last().unwrap().stage, None);
    }

    /// Regression test (#2151): the spawn call site passes the derived
    /// label as the title. Verify that the title becomes the todo's
    /// `content` and the prompt becomes `details`.
    #[test]
    fn spawn_lane_title_becomes_content_prompt_becomes_details() {
        let todos: Vec<TodoItem> = vec![];
        let title = "fix parser error";
        let prompt = "Review the diff\nand fix the bug";
        let (out, id) = ensure_spawn_lane(&todos, "fix parser", None, title, Some(prompt), "s1");
        assert_eq!(id, "lane::fix parser");
        let added = out.last().unwrap();
        // content must be the derived label, NOT the prompt's first line.
        assert_eq!(added.content, "fix parser error");
        assert_ne!(added.content, "Review the diff");
        // details carries the full prompt.
        assert_eq!(
            added.details.as_deref(),
            Some("Review the diff\nand fix the bug")
        );
    }

    /// A label reused in another phase, or equal to an existing todo's name,
    /// must not create a duplicate name: the todo tool rejects those plans.
    #[test]
    fn spawn_lane_name_stays_unique_within_the_plan() {
        let todos = vec![item("docs", "completed", Some(1), Some("docs"))];
        let (out, id) = ensure_spawn_lane(&todos, "docs", Some(2), "docs", None, "s1");
        assert_eq!(id, "lane:2:docs");
        assert_eq!(out.last().unwrap().content, "docs (2)");
        let (out, _) = ensure_spawn_lane(&out, "docs", Some(3), "docs", None, "s2");
        assert_eq!(out.last().unwrap().content, "docs (3)");
    }
}
