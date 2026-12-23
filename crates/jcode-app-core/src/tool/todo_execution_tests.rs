// Purpose: Exercise dependency subscriptions, terminal races, invalid edits and incremental write accounting.
// Invariants: Reject invalid new references before saving or enabling delivery and allow unrelated changes to historical waits.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo_execution_tests.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo/input.rs
// ├── crates/jcode-app-core/src/tool/todo/patch.rs
// ├── crates/jcode-app-core/src/tool/todo_quality_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/plan_writes.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-todo-policy/src/await_dependency.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

#[test]
fn waiting_on_patch_supports_set_and_clear() {
    let initial = json!([{"id":"a", "content":"A", "status":"pending", "priority":"high", "waiting_on":["old"]}]);
    for waiting_on in [json!(["new"]), json!([]), Value::Null] {
        let input = apply_todo_patch(
            json!({"update":[{"id":"a", "waiting_on":waiting_on}]}),
            || initial.clone(),
        )
        .unwrap();
        let parsed = parse_todo_input(input).unwrap();
        let actual = &parsed.todos.unwrap()[0].waiting_on;
        assert_eq!(
            actual,
            &if waiting_on.is_null() {
                vec![]
            } else {
                serde_json::from_value::<Vec<String>>(waiting_on).unwrap()
            }
        );
    }
    let input = apply_todo_patch(json!({"add":[{"id":"b", "content":"B", "status":"pending", "priority":"high", "phase":1, "lane":"test", "waiting_on":["new"]}]}), || initial.clone()).unwrap();
    assert_eq!(
        parse_todo_input(input).unwrap().todos.unwrap()[1].waiting_on,
        vec!["new"]
    );
}

#[tokio::test]
async fn background_dependencies_validate_session_and_arm_wake() {
    let manager = crate::background::BackgroundTaskManager::new();
    let session = format!("todo-dependency-{}", uuid::Uuid::new_v4());
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let task = manager
        .spawn_with_notify("test", None, &session, false, false, |_| async move {
            let _ = wait.await;
            Ok(crate::background::TaskResult::completed(Some(0)))
        })
        .await;
    let item = TodoItem {
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec![task.task_id.clone()],
        ..Default::default()
    };
    assert!(
        prepare_background_dependencies(
            &manager,
            "other-session",
            &[],
            std::slice::from_ref(&item)
        )
        .await
        .is_err()
    );
    let unknown = TodoItem {
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec!["missing-task".into()],
        ..Default::default()
    };
    assert!(
        prepare_background_dependencies(&manager, &session, &[], &[item.clone(), unknown])
            .await
            .is_err()
    );
    let status = manager.status(&task.task_id).await.unwrap();
    assert!(
        !status.notify && !status.wake,
        "invalid writes must not change delivery"
    );
    for status in ["completed", "cancelled"] {
        let mut closed = item.clone();
        closed.status = status.into();
        prepare_background_dependencies(&manager, &session, &[], &[closed])
            .await
            .unwrap();
        let delivery = manager.status(&task.task_id).await.unwrap();
        assert!(
            !delivery.notify && !delivery.wake,
            "closed todos must not arm wakes"
        );
    }
    let mut blocked = item.clone();
    blocked.requires_user_auth = Some(crate::todo::TodoUserAuth {
        reason: "Required data is permanently unavailable".into(),
    });
    prepare_background_dependencies(&manager, &session, &[], std::slice::from_ref(&blocked))
        .await
        .unwrap();
    let delivery = manager.status(&task.task_id).await.unwrap();
    assert!(
        !delivery.notify && !delivery.wake,
        "todos awaiting user authorization keep dependencies without arming delivery"
    );
    // A peer can still need the same task: the authorization pause must
    // not disable delivery for another actionable todo.
    prepare_background_dependencies(&manager, &session, &[], &[blocked, item.clone()])
        .await
        .unwrap();
    let status = manager.status(&task.task_id).await.unwrap();
    assert!(status.notify && status.wake);
    let mut events = Bus::global().subscribe();
    release.send(()).unwrap();
    let completion = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let BusEvent::BackgroundTaskCompleted(event) = events.recv().await.unwrap()
                && event.task_id == task.task_id
            {
                break event;
            }
        }
    })
    .await
    .expect("completion must be delivered without a TUI");
    assert!(completion.notify && completion.wake);
    assert_eq!(
        manager.status(&task.task_id).await.unwrap().status,
        crate::bus::BackgroundTaskStatus::Completed
    );
    prepare_background_dependencies(&manager, &session, &[], &[item])
        .await
        .unwrap();
}

#[tokio::test]
async fn await_dependencies_validate_before_delivery_and_accept_terminal_race() {
    let _guard = crate::storage::lock_test_env();
    let key = format!("todo-await-{}", uuid::Uuid::new_v4());
    let session = "todo-await-owner";
    let id = crate::todo::await_dependency::dependency_id(&key, 1);
    let path = crate::storage::runtime_dir()
        .join(crate::todo::await_dependency::STATE_DIR)
        .join(format!("{key}.json"));
    let mut state = json!({
        "key": key, "session_id": session, "swarm_id": "swarm",
        "target_status": ["completed"], "requested_ids": ["worker"],
        "created_at_unix_ms": 1, "deadline_unix_ms": u64::MAX,
        "background": true, "notify": false, "wake": false, "final_response": null
    });
    crate::storage::write_json_fast(&path, &state).unwrap();
    let manager = crate::background::BackgroundTaskManager::new();
    let item = TodoItem {
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec![id.clone()],
        ..Default::default()
    };
    assert!(
        prepare_background_dependencies(&manager, "foreign", &[], std::slice::from_ref(&item))
            .await
            .is_err()
    );
    let invalid = TodoItem {
        requires_user_auth: None,
        waiting_reason: None,
        waiting_on: vec!["await-unknown-1".into()],
        ..Default::default()
    };
    assert!(
        prepare_background_dependencies(&manager, session, &[], &[item.clone(), invalid])
            .await
            .is_err()
    );
    let unchanged: Value = crate::storage::read_json(&path).unwrap();
    assert_eq!(unchanged["wake"], false);
    prepare_background_dependencies(&manager, session, &[], std::slice::from_ref(&item))
        .await
        .unwrap();
    let subscribed: Value = crate::storage::read_json(&path).unwrap();
    assert_eq!(subscribed["notify"], true);
    assert_eq!(subscribed["wake"], true);
    state["final_response"] = json!({"completed": true, "members": [], "summary": "done", "resolved_at_unix_ms": crate::todo::await_dependency::now_unix_ms()});
    crate::storage::write_json_fast(&path, &state).unwrap();
    prepare_background_dependencies(&manager, session, &[], std::slice::from_ref(&item))
        .await
        .unwrap();
    assert!(!crate::todo::await_dependency::running(
        &crate::storage::runtime_dir(),
        &id,
        session
    ));
    std::fs::remove_file(path).unwrap();
    // Historical IDs can remain on the same todo after state cleanup.
    prepare_background_dependencies(
        &manager,
        session,
        std::slice::from_ref(&item),
        std::slice::from_ref(&item),
    )
    .await
    .unwrap();
    assert!(
        prepare_background_dependencies(&manager, session, &[], &[item])
            .await
            .is_err()
    );
}

#[tokio::test]
async fn invalid_background_dependencies_do_not_write_state() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    let session = format!("todo-invalid-dependency-{}", uuid::Uuid::new_v4());
    let task = crate::background::global()
        .spawn("test", "different-session", |_| async {
            Ok(crate::background::TaskResult::completed(Some(0)))
        })
        .await;
    for id in [
        "missing-task",
        "",
        "../escape",
        "/absolute",
        "a/b",
        "a\\b",
        "a.b",
        task.task_id.as_str(),
    ] {
        let result = TodoTool::new().execute(json!({
            "todos":[{"id":"a", "content":"A", "status":"pending", "priority":"high", "waiting_on":[id]}],
            "plan":{"user_intention":"must not be saved"},
            "goals":[{"feedback_loop":"must not be saved", "delivery_state":"not_started"}]
        }), test_ctx(&session)).await;
        assert!(result.is_err());
        if id.contains(['/', '\\', '.']) {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("Invalid waiting_on")
            );
        }
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "rejected dependencies must not persist todos, assessments, or write statistics"
        );
    }
    if let Some(home) = previous_home {
        crate::env::set_var("JCODE_HOME", home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[tokio::test]
async fn missing_historical_dependencies_allow_unrelated_writes_but_not_new_refs() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    let session = "todo-retained-missing-background";
    let stored = vec![
        TodoItem {
            id: "old".into(),
            content: "old".into(),
            status: "completed".into(),
            priority: "high".into(),
            requires_user_auth: None,
            waiting_reason: None,
            waiting_on: vec!["removed-bg-task".into()],
            ..Default::default()
        },
        TodoItem {
            id: "other".into(),
            content: "other".into(),
            status: "pending".into(),
            priority: "high".into(),
            ..Default::default()
        },
    ];
    save_todos(session, &stored).unwrap();
    let tool = TodoTool::new();
    tool.execute(
        json!({"plan":{"user_intention":"assessment update"}}),
        test_ctx(session),
    )
    .await
    .unwrap();
    tool.execute(
        json!({"update":[{"id":"other", "status":"in_progress"}]}),
        test_ctx(session),
    )
    .await
    .unwrap();
    let before = load_todos(session).unwrap();
    assert_eq!(before[0].waiting_on, vec!["removed-bg-task"]);
    assert!(
        tool.execute(
            json!({"update":[{"id":"other", "waiting_on":["removed-bg-task"]}]}),
            test_ctx(session)
        )
        .await
        .is_err()
    );
    assert_eq!(load_todos(session).unwrap(), before);
    match previous_home {
        Some(home) => crate::env::set_var("JCODE_HOME", home),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

/// Issue #695, the visibly-stale case. The todos panel renders the
/// ungrouped goal unconditionally (not only as a group header), so an
/// ungrouped goal left over from a previous flat todo list is exactly what
/// the reporter saw frozen in the panel.
#[tokio::test]
async fn patch_mode_accepts_phase_and_lane_and_counts_write_modes() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    let session = "todo-phase-lane";
    let tool = TodoTool::new();

    // Full write using the card's words.
    tool.execute(
        json!({"todos": [{"content": "a", "status": "pending", "priority": "high",
                          "id": "a", "confidence": "plausible",
                          "phase": 2, "lane": "parser"}]}),
        test_ctx(session),
    )
    .await
    .expect("full write with phase/lane");
    let todos = load_todos(session).unwrap();
    assert_eq!(todos[0].stage, Some(2));
    assert_eq!(todos[0].group.as_deref(), Some("parser"));

    // Patch moving it with the same words.
    tool.execute(
        json!({"update": [{"id": "a", "phase": 3, "lane": "ui"}]}),
        test_ctx(session),
    )
    .await
    .expect("patch with phase/lane");
    let todos = load_todos(session).unwrap();
    assert_eq!(todos[0].stage, Some(3));
    assert_eq!(todos[0].group.as_deref(), Some("ui"));

    tool.execute(json!({}), test_ctx(session))
        .await
        .expect("read");
    let counts: HashMap<String, u64> = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("stats/todo-write-modes.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(counts.get("full"), Some(&1));
    assert_eq!(counts.get("patch"), Some(&1));
    assert_eq!(counts.get("read"), Some(&1));

    if let Some(home) = previous_home {
        crate::env::set_var("JCODE_HOME", home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[tokio::test]
async fn patch_mode_updates_adds_and_removes_without_resending_the_list() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    let session = "todo-patch-mode";
    let tool = TodoTool::new();

    tool.execute(
        json!({"todos": [
            {"content": "a", "status": "pending", "priority": "high", "id": "a",
             "confidence": "plausible", "stage": 1, "group": "lane", "details": "keep me"},
            {"content": "b", "status": "pending", "priority": "high", "id": "b",
             "confidence": "plausible", "stage": 1, "group": "lane"},
        ]}),
        test_ctx(session),
    )
    .await
    .expect("initial write");

    // Status change by id: every other field and todo is untouched.
    tool.execute(
        json!({"update": [{"id": "a", "status": "completed",
                           "completion_confidence": "validated"}]}),
        test_ctx(session),
    )
    .await
    .expect("update");
    let todos = load_todos(session).unwrap();
    assert_eq!(todos[0].status, "completed");
    assert_eq!(todos[0].stage, Some(1));
    assert_eq!(todos[0].group.as_deref(), Some("lane"));
    assert_eq!(todos[0].details.as_deref(), Some("keep me"));
    assert_eq!(todos[1].status, "pending");

    // Insert after a given id, then remove one.
    tool.execute(
        json!({"add": [{"content": "between", "status": "pending", "priority": "high",
                        "id": "m", "confidence": "plausible", "after": "a"}],
               "remove": ["b"]}),
        test_ctx(session),
    )
    .await
    .expect("add + remove");
    let ids: Vec<String> = load_todos(session)
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(ids, ["a", "m"]);

    // Mistakes are rejected instead of silently doing something else.
    for bad in [
        json!({"update": [{"id": "nope", "status": "completed"}]}),
        json!({"add": [{"content": "dup", "status": "pending", "priority": "high",
                        "id": "a", "confidence": "plausible"}]}),
        json!({"update": [{"id": "a", "status": "finished-ish"}]}),
        json!({"todos": [], "update": [{"id": "a", "status": "pending"}]}),
    ] {
        assert!(
            tool.execute(bad.clone(), test_ctx(session)).await.is_err(),
            "{bad}"
        );
    }
    assert_eq!(
        load_todos(session).unwrap().len(),
        2,
        "failed patches change nothing"
    );

    if let Some(home) = previous_home {
        crate::env::set_var("JCODE_HOME", home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[path = "todo_tests/plan_writes.rs"]
mod plan_writes;

#[path = "todo_quality_tests.rs"]
mod quality;
