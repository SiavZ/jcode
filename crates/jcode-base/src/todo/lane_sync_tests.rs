// Purpose: Exercise coordinator and worker edits, lane summaries and full-list replacement through disk state.
// Invariants: Retain assignment, phase and waiting metadata across bidirectional writes.
// Outbound module/file tree:
// crates/jcode-base/src/todo/lane_sync_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/store.rs
// └── external: tempfile [test]
use super::*;

fn laned(id: &str, stage: u32, group: &str) -> TodoItem {
    TodoItem {
        id: id.into(),
        content: format!("task {id}"),
        status: "pending".into(),
        priority: "high".into(),
        stage: Some(stage),
        group: Some(group.into()),
        ..Default::default()
    }
}

#[test]
fn lane_change_summary_names_added_removed_and_changed() {
    let a = laned("a", 1, "g");
    let mut b = laned("b", 1, "g");
    let c = laned("c", 1, "g");
    let before = vec![a.clone(), b.clone()];
    b.status = "completed".into();
    let after = vec![b, c];
    assert_eq!(
        lane_change_summary(&before, &after),
        "added: task c; removed: task a; changed: task b"
    );
    assert_eq!(lane_change_summary(&before, &before), "reordered");
}

#[test]
fn launched_lane_mirrors_both_ways_through_real_todo_files() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());

    let boss = "session_boss_1";
    let fox = "session_fox_2";
    let mut initial = vec![
        laned("p1", 1, "parser"),
        laned("u1", 1, "ui"),
        laned("p2", 1, "parser"),
    ];
    initial[0].waiting_on = vec!["boss-task".into()];
    save_todos(boss, &initial).unwrap();

    // Seeding: the worker's todo list becomes exactly its lane.
    let seeded = link_worker_lane(boss, fox, "lane:1:parser").unwrap();
    assert_eq!(seeded.len(), 2);
    assert_eq!(load_todos(fox).unwrap(), seeded);
    assert!(seeded.iter().all(|todo| todo.waiting_on.is_empty()));

    // Worker edits flow back to the coordinator, in place, tagged.
    let mut mine = load_todos(fox).unwrap();
    mine[0].status = "completed".into();
    mine[1].status = "in_progress".into();
    mine[0].waiting_on = vec!["fox-task-1".into()];
    mine[1].waiting_on = vec!["fox-task-2".into()];
    mine.push(TodoItem {
        id: "p3".into(),
        content: "add lexer tests".into(),
        status: "pending".into(),
        priority: "high".into(),
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec!["fox-new-task".into()],
        ..Default::default()
    });
    save_todos(fox, &mine).unwrap();
    let boss_view = load_todos(boss).unwrap();
    let ids: Vec<&str> = boss_view.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p2", "p3", "u1"]);
    assert_eq!(boss_view[0].status, "completed");
    assert_eq!(boss_view[0].waiting_on, vec!["boss-task"]);
    assert!(
        boss_view[1..3]
            .iter()
            .all(|todo| todo.waiting_on.is_empty())
    );
    assert_eq!(boss_view[2].group.as_deref(), Some("parser"));
    assert!(
        boss_view[..3]
            .iter()
            .all(|t| t.assigned_to.as_deref() == Some(fox))
    );

    // Coordinator edits to the lane reach the worker (last save wins).
    let mut edited = load_todos(boss).unwrap();
    edited[2].content = "add lexer + parser tests".into();
    edited[3].status = "completed".into(); // other lane: worker unaffected
    edited.swap(0, 1); // references must follow IDs, not list positions
    save_todos(boss, &edited).unwrap();
    let worker_view = load_todos(fox).unwrap();
    assert_eq!(worker_view.len(), 3);
    assert_eq!(worker_view[2].content, "add lexer + parser tests");
    assert!(worker_view.iter().all(|t| t.id != "u1"));
    for (id, dependency) in [
        ("p1", "fox-task-1"),
        ("p2", "fox-task-2"),
        ("p3", "fox-new-task"),
    ] {
        assert_eq!(
            worker_view
                .iter()
                .find(|todo| todo.id == id)
                .unwrap()
                .waiting_on,
            vec![dependency]
        );
    }
    // No echo: the coordinator list is exactly what it saved.
    assert_eq!(load_todos(boss).unwrap(), edited);
    assert_eq!(
        lane_change_summary(&mine, &worker_view),
        "changed: add lexer + parser tests"
    );

    // Withdrawing the entire lane must clear the worker's active plan too.
    let remaining: Vec<_> = edited.into_iter().filter(|todo| todo.id == "u1").collect();
    save_todos(boss, &remaining).unwrap();
    assert!(load_todos(fox).unwrap().is_empty());
    assert_eq!(load_todos(boss).unwrap(), remaining);

    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[test]
fn worker_replacement_save_persists_assigned_lane_and_phase_on_both_sides() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());

    let root = "session_canonical_root";
    let worker = "session_canonical_worker";
    let assigned = laned("assigned", 2, "automatic assignment reports");
    let unrelated = laned("unrelated", 3, "other lane");
    save_todos(root, &[assigned.clone(), unrelated.clone()]).unwrap();
    link_worker_lane(root, worker, &stages::lane_id(&assigned)).unwrap();

    // A worker-authored full phases replacement changes ids, lane and phase.
    let mut replacement = vec![
        laned("replacement", 9, "server output reports"),
        laned("added", 10, "another worker lane"),
    ];
    replacement[0].content = "updated worker task".into();
    replacement[0].status = "completed".into();
    replacement[0].details = Some("keep worker details".into());
    replacement[0].waiting_on = vec!["worker-local-task".into()];
    replacement[1].status = "in_progress".into();
    save_todos(worker, &replacement).unwrap();

    let worker_saved = load_todos(worker).unwrap();
    let root_saved = load_todos(root).unwrap();
    let expected_worker: Vec<TodoItem> = replacement
        .iter()
        .map(|todo| TodoItem {
            group: assigned.group.clone(),
            stage: assigned.stage,
            ..todo.clone()
        })
        .collect();
    assert_eq!(worker_saved, expected_worker);
    assert_eq!(root_saved.len(), 3);
    assert_eq!(root_saved[2], unrelated);
    for (root_todo, worker_todo) in root_saved[..2].iter().zip(&worker_saved) {
        assert_eq!(root_todo.group, worker_todo.group);
        assert_eq!(root_todo.stage, Some(2));
        assert_eq!(root_todo.content, worker_todo.content);
        assert_eq!(root_todo.status, worker_todo.status);
        assert_eq!(root_todo.details, worker_todo.details);
        assert_eq!(root_todo.assigned_to.as_deref(), Some(worker));
        assert!(root_todo.waiting_on.is_empty());
    }
    assert_eq!(
        jcode_todo_policy::store::load_snapshot(dir.path(), worker).todos,
        worker_saved
    );
    assert_eq!(
        jcode_todo_policy::store::load_snapshot(dir.path(), root).todos,
        root_saved
    );

    save_todos("session_unlinked", &replacement).unwrap();
    assert_eq!(load_todos("session_unlinked").unwrap(), replacement);
    assert_eq!(load_todos(root).unwrap(), root_saved);
    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}
