// Purpose: Check state paths, coordinator and worker views, running job filters and review acknowledgement errors.
// Invariants: Use temporary homes and verify that corrupt review data survives failed writes and foreign jobs stay excluded.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/store/tests.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/stages/layout.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-todo-policy/src/store/files.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;
use crate::{GateObservation, GateObservationKind, TodoItem};

#[test]
fn a_test_process_never_uses_the_shared_background_task_dir() {
    let dir = background_task_dir();
    assert_ne!(dir, std::env::temp_dir().join("jcode-bg-tasks"));
    assert_eq!(dir, background_task_dir());
}

#[test]
fn review_acknowledgement_propagates_corrupt_or_unreadable_state() {
    let dir = std::env::temp_dir().join(format!("todo-review-errors-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("todos")).unwrap();
    let path = todo_file_path(&dir, "owner", TodoFile::ReviewState);
    let effects = || TodoEffects {
        mark_long_session_review_delivered: true,
        ..Default::default()
    };
    assert!(apply_effects(&dir, "owner", effects()).is_ok());
    std::fs::write(&path, "invalid-review").unwrap();
    assert!(apply_effects(&dir, "owner", effects()).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "invalid-review");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(apply_effects(&dir, "owner", effects()).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn worker_replacement_persists_coordinator_lane_and_phase_on_both_sides() {
    let dir = std::env::temp_dir().join(format!("todo-canonical-lane-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("todos")).unwrap();
    let write = |session, file, value: serde_json::Value| {
        std::fs::write(todo_file_path(&dir, session, file), value.to_string()).unwrap();
    };
    let assigned = TodoItem {
        id: "assigned".into(),
        content: "original assignment".into(),
        status: "pending".into(),
        group: Some("automatic assignment reports".into()),
        stage: Some(2),
        ..Default::default()
    };
    let unrelated = TodoItem {
        id: "other".into(),
        group: Some("unrelated".into()),
        stage: Some(3),
        ..Default::default()
    };
    let coordinator = vec![assigned.clone(), unrelated.clone()];
    let link = crate::stages::LaneLink {
        coordinator: "root".into(),
        worker: "worker".into(),
        lane: crate::stages::lane_id(&assigned),
    };
    write(
        "root",
        TodoFile::Todos,
        serde_json::to_value(&coordinator).unwrap(),
    );
    for session in ["root", "worker"] {
        write(
            session,
            TodoFile::LaneLinks,
            serde_json::to_value([&link]).unwrap(),
        );
    }
    // A full phases replacement can change every item id, lane and phase.
    let replacement = vec![TodoItem {
        id: "replacement".into(),
        content: "updated task content".into(),
        status: "completed".into(),
        details: Some("worker-authored details".into()),
        group: Some("server output reports".into()),
        stage: Some(9),
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec!["worker-task".into()],
        ..Default::default()
    }];
    let canonical = canonicalize_worker_todos(&dir, "worker", &replacement);
    let mut expected = replacement[0].clone();
    expected.group = assigned.group.clone();
    expected.stage = assigned.stage;
    assert_eq!(canonical, [expected]);
    write(
        "worker",
        TodoFile::Todos,
        serde_json::to_value(&canonical).unwrap(),
    );
    let persisted_worker = load_snapshot(&dir, "worker").todos;
    assert_eq!(persisted_worker, canonical);
    let merged = crate::stages::merge_worker_lane(&coordinator, &link, &persisted_worker).unwrap();
    write(
        "root",
        TodoFile::Todos,
        serde_json::to_value(&merged).unwrap(),
    );
    let persisted_root = load_snapshot(&dir, "root").todos;
    assert_eq!(persisted_root[1], unrelated);
    assert_eq!(persisted_root[0].group, persisted_worker[0].group);
    assert_eq!(persisted_root[0].stage, Some(2));
    assert_eq!(persisted_root[0].content, replacement[0].content);
    assert_eq!(persisted_root[0].status, "completed");
    assert_eq!(
        canonicalize_worker_todos(&dir, "worker", &canonical),
        canonical
    );
    assert_eq!(
        canonicalize_worker_todos(&dir, "root", &replacement),
        replacement
    );
    assert_eq!(
        canonicalize_worker_todos(&dir, "unlinked", &replacement),
        replacement
    );
    std::fs::remove_file(todo_file_path(&dir, "root", TodoFile::Todos)).unwrap();
    assert_eq!(
        canonicalize_worker_todos(&dir, "worker", &replacement),
        replacement
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn snapshots_include_only_referenced_running_tasks_in_the_same_session() {
    let dir = std::env::temp_dir().join(format!("todo-background-snapshot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("todos")).unwrap();
    let tasks = dir.join("background");
    std::fs::create_dir_all(&tasks).unwrap();
    let todo = crate::TodoItem {
        id: "validate".into(),
        status: "pending".into(),
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec![
            "running".into(),
            "finished".into(),
            "failed".into(),
            "foreign".into(),
            "missing".into(),
            "broken".into(),
            "unowned".into(),
            "../escape".into(),
            "running".into(),
        ],
        ..Default::default()
    };
    std::fs::write(
        todo_file_path(&dir, "s", TodoFile::Todos),
        serde_json::to_string(&[todo]).unwrap(),
    )
    .unwrap();
    for (id, session, status) in [
        ("running", "s", "running"),
        ("finished", "s", "completed"),
        ("failed", "s", "failed"),
        ("foreign", "other", "running"),
        ("unreferenced", "s", "running"),
    ] {
        std::fs::write(
            tasks.join(format!("{id}.status.json")),
            serde_json::json!({
                "task_id": id, "session_id": session, "status": status,
                "owner_pid": std::process::id()
            })
            .to_string(),
        )
        .unwrap();
    }
    std::fs::write(tasks.join("broken.status.json"), "not json").unwrap();
    std::fs::write(
        tasks.join("unowned.status.json"),
        serde_json::json!({
            "task_id": "unowned", "session_id": "s", "status": "running"
        })
        .to_string(),
    )
    .unwrap();
    let state = load_snapshot_with_background_dir(&dir, "s", &tasks);
    assert_eq!(state.running_background_tasks, ["running"]);
    std::fs::remove_file(tasks.join("running.status.json")).unwrap();
    assert!(
        load_snapshot_with_background_dir(&dir, "s", &tasks)
            .running_background_tasks
            .is_empty()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn layout_matches_runtime_file_names() {
    let home = Path::new("/h");
    assert_eq!(
        todo_file_path(home, "s", TodoFile::Todos),
        Path::new("/h/todos/s.json")
    );
    assert_eq!(
        todo_file_path(home, "s", TodoFile::GateObservations),
        Path::new("/h/todos/s-gate-observations.json")
    );
    assert!(!is_safe_session_id("../x"));
    assert!(is_safe_session_id("session_a_1_ff"));
}

#[test]
fn snapshot_reads_state_and_effects_consume_it() {
    let dir = std::env::temp_dir().join(format!("todo-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("todos")).unwrap();
    let write = |file, value: serde_json::Value| {
        std::fs::write(todo_file_path(&dir, "s", file), value.to_string()).unwrap()
    };
    let todos = vec![TodoItem {
        content: "a".into(),
        status: "pending".into(),
        ..Default::default()
    }];
    write(TodoFile::Todos, serde_json::to_value(&todos).unwrap());
    let observation = GateObservation {
        kind: GateObservationKind::ClosedFeedbackLoop,
        group: None,
        state: None,
    };
    write(
        TodoFile::GateObservations,
        serde_json::to_value([&observation]).unwrap(),
    );
    let old = TodoReviewState {
        cycle_started_at: chrono::Utc::now() - chrono::Duration::hours(2),
        review_delivered: false,
    };
    write(TodoFile::ReviewState, serde_json::to_value(&old).unwrap());

    let snapshot = load_snapshot(&dir, "s");
    assert_eq!(snapshot.todos, todos);
    assert_eq!(snapshot.gate_observations, vec![observation]);
    assert!(snapshot.long_session_review_due);

    apply_effects(
        &dir,
        "s",
        TodoEffects {
            clear_gate_observations: true,
            mark_long_session_review_delivered: true,
        },
    )
    .unwrap();
    let after = load_snapshot(&dir, "s");
    assert!(after.gate_observations.is_empty());
    assert!(!after.long_session_review_due);
    // Idempotent.
    apply_effects(
        &dir,
        "s",
        TodoEffects {
            clear_gate_observations: true,
            mark_long_session_review_delivered: true,
        },
    )
    .unwrap();
    assert_eq!(load_snapshot(&dir, "missing"), TodoSnapshot::default());
    let _ = std::fs::remove_dir_all(&dir);
}
