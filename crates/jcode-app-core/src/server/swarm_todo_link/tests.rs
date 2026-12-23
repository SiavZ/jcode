// Purpose: Check completion snapshots, stage dependencies and early release after worker saves.
// Invariants: Dependencies must remain blocked when a required item disappears or is cancelled.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_todo_link/tests.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/resync.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-plan/src/graph.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-task-types/src/todo.rs
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_todo_link/tests.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// └── crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
use super::*;

fn todo(id: &str, status: &str, stage: Option<u32>) -> TodoItem {
    TodoItem {
        id: id.to_string(),
        content: format!("task {id}"),
        status: status.to_string(),
        priority: "high".to_string(),
        stage,
        ..Default::default()
    }
}

fn laned(id: &str, stage: u32, group: &str) -> TodoItem {
    let mut item = todo(id, "pending", Some(stage));
    item.group = Some(group.to_string());
    item
}

#[test]
fn completion_lane_snapshot_preserves_incomplete_and_cancelled_tasks() {
    let mut completed = laned("offline", 1, "security");
    completed.status = "completed".into();
    let mut cancelled = laned("obsolete", 1, "security");
    cancelled.status = "cancelled".into();
    let snapshot = completion_lane_plan(&[
        completed,
        laned("live acceptance", 1, "security"),
        cancelled,
    ])
    .unwrap();
    assert!(snapshot.contains("Phase 1 · security: 1/3 completed"));
    assert!(snapshot.contains("- [completed] task offline"));
    assert!(snapshot.contains("- [pending] task live acceptance"));
    assert!(snapshot.contains("- [cancelled] task obsolete"));
    assert_eq!(completion_lane_plan(&[]), None);
}

#[test]
fn completion_lane_snapshot_bounds_tasks_and_preserves_total() {
    let todos: Vec<_> = (0..30).map(|i| laned(&i.to_string(), 2, "tests")).collect();
    let snapshot = completion_lane_plan(&todos).unwrap();
    assert!(snapshot.contains("0/30 completed"));
    assert!(snapshot.contains("18 more tasks"));
    assert_eq!(snapshot.lines().count(), 14);
}

fn deps(items: &[PlanItem]) -> Vec<(String, Vec<String>)> {
    items
        .iter()
        .map(|item| (item.id.clone(), item.blocked_by.clone()))
        .collect()
}

#[test]
fn explicit_item_completion_releases_lane_before_source_lane_or_phase() {
    let mut early = laned("consumer", 2, "consumer");
    early.lane_after = Some(vec!["contract".into()]);
    let mut todos = vec![
        laned("contract", 1, "api"),
        laned("implementation", 1, "api"),
        laned("unrelated", 1, "docs"),
        early,
        laned("default", 2, "default"),
    ];
    let before = plan_items_from_todos(&todos);
    let consumer = before
        .iter()
        .find(|item| item.id == "lane:2:consumer")
        .unwrap();
    assert_eq!(consumer.blocked_by, vec!["lane:1:api"]);
    assert!(
        !crate::plan::summarize_plan_graph(&before)
            .ready_ids
            .contains(&consumer.id)
    );
    todos[0].status = "completed".into();
    let after = resync_lane_plan(&todos, &before).unwrap();
    assert_eq!(
        crate::plan::newly_ready_item_ids(&before, &after),
        vec!["lane:2:consumer"]
    );
    let default = after
        .iter()
        .find(|item| item.id == "lane:2:default")
        .unwrap();
    assert_eq!(default.blocked_by, vec!["lane:1:api", "lane:1:docs"]);
    assert_eq!(todos[1].status, "pending");
}

#[test]
fn explicit_dependencies_require_all_items_and_fail_closed_on_removal_or_cancel() {
    let mut consumer = laned("consumer", 3, "consumer");
    consumer.lane_after = Some(vec!["a".into(), "b".into()]);
    let mut todos = vec![laned("a", 1, "source"), laned("b", 1, "source"), consumer];
    assert_eq!(
        plan_items_from_todos(&todos)[1].blocked_by,
        vec!["lane:1:source"]
    );
    todos[0].status = "completed".into();
    assert_eq!(
        plan_items_from_todos(&todos)[1].blocked_by,
        vec!["lane:1:source"]
    );
    todos[1].status = "cancelled".into();
    let cancelled = plan_items_from_todos(&todos);
    assert!(
        crate::plan::summarize_plan_graph(&cancelled)
            .ready_ids
            .is_empty()
    );
    todos.remove(1);
    assert!(
        crate::plan::summarize_plan_graph(&plan_items_from_todos(&todos))
            .ready_ids
            .is_empty()
    );
}

#[test]
fn worker_item_save_unblocks_consumer_while_worker_lane_is_unfinished() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let mut consumer = laned("consumer", 2, "consumer");
    consumer.lane_after = Some(vec!["contract".into()]);
    let todos = vec![
        laned("contract", 1, "api"),
        laned("implementation", 1, "api"),
        laned("unrelated", 1, "docs"),
        consumer,
    ];
    crate::todo::save_todos("early-coordinator", &todos).unwrap();
    let before = plan_items_from_todos(&todos);
    seed_spawn_lane("early-coordinator", "early-worker", "lane:1:api").unwrap();
    let mut worker = crate::todo::load_todos("early-worker").unwrap();
    worker[0].status = "completed".into();
    crate::todo::save_todos("early-worker", &worker).unwrap();
    let updated = crate::todo::load_todos("early-coordinator").unwrap();
    let after = resync_lane_plan(&updated, &before).unwrap();
    assert!(
        crate::plan::summarize_plan_graph(&after)
            .ready_ids
            .contains(&"lane:2:consumer".into())
    );
    assert_eq!(updated[1].status, "pending");
    assert_eq!(updated[2].status, "pending");
    if let Some(previous_home) = previous_home {
        crate::env::set_var("JCODE_HOME", previous_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn sequential_todos_chain() {
    let items = plan_items_from_todos(&[todo("a", "pending", None), todo("b", "pending", None)]);
    assert_eq!(
        deps(&items),
        vec![
            ("lane:todo:a".into(), vec![]),
            ("lane:todo:b".into(), vec!["lane:todo:a".to_string()])
        ]
    );
}

#[test]
fn each_lane_is_one_item_and_stages_chain() {
    let items = plan_items_from_todos(&[
        laned("p1", 1, "parser"),
        laned("u1", 1, "ui"),
        laned("p2", 1, "parser"),
        laned("i1", 2, "integration"),
        laned("i2", 2, "integration"),
        laned("r1", 2, "release"),
    ]);
    let stage_one = vec!["lane:1:parser".to_string(), "lane:1:ui".to_string()];
    assert_eq!(
        deps(&items),
        vec![
            ("lane:1:parser".into(), vec![]),
            ("lane:1:ui".into(), vec![]),
            ("lane:2:integration".into(), stage_one.clone()),
            ("lane:2:release".into(), stage_one),
        ]
    );
    // One agent gets the whole lane, so the item names every step.
    assert_eq!(items[0].content, "parser: task p1, task p2");
    assert_eq!(items[0].subsystem.as_deref(), Some("parser"));
}

#[test]
fn stages_order_and_completed_todos_are_skipped() {
    let items = plan_items_from_todos(&[
        todo("done", "completed", Some(1)),
        todo("a", "pending", Some(1)),
        todo("b", "pending", Some(2)),
        todo("c", "in_progress", Some(2)),
        todo("d", "pending", Some(3)),
        todo("x", "cancelled", Some(3)),
    ]);
    let lane = |id: &str| format!("lane:todo:{id}");
    assert_eq!(
        deps(&items),
        vec![
            (lane("a"), vec![]),
            (lane("b"), vec![lane("a")]),
            (lane("c"), vec![lane("a")]),
            (lane("d"), vec![lane("b"), lane("c")]),
        ]
    );
    assert!(items.iter().all(|item| item.status == "queued"));
}

mod assignments;
