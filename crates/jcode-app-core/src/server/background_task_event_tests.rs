// Purpose: Check completion fanout, detached T3 delivery, todo truncation and correlated tool updates.
// Invariants: Keep lifecycle-only completion silent and preserve status outside the bounded detail window.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/background_task_event_tests.rs
// ├── crates/jcode-app-core/src/server/background_progress.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Verify background lifecycle/progress fanout to attached session clients.
use super::*;
use crate::bus::{BatchProgress, ToolEvent, ToolStatus};

#[tokio::test]
async fn silent_background_completion_fanouts_lifecycle_only() {
    let (event_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let member = SwarmMember {
        session_id: "silent-session".into(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: None,
        swarm_enabled: true,
        status: "idle".into(),
        detail: None,
        task_label: None,
        friendly_name: None,
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".into(),
        joined_at: std::time::Instant::now(),
        last_status_change: std::time::Instant::now(),
        is_headless: false,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: Default::default(),
    };
    let members = Arc::new(RwLock::new(HashMap::from([(
        "silent-session".into(),
        member,
    )])));
    let sessions = Arc::new(super::super::session_manager::SessionManager::new());
    let queues = Arc::new(RwLock::new(HashMap::new()));
    let (swarm_tx, _) = broadcast::channel(8);
    let task = crate::bus::BackgroundTaskCompleted {
        task_id: "silent-completion".into(),
        tool_name: "bash".into(),
        display_name: None,
        session_id: "silent-session".into(),
        status: crate::bus::BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done".into(),
        output_file: "silent.output".into(),
        duration_secs: 1.0,
        notify: false,
        wake: false,
    };
    dispatch_background_task_completion(
        &task,
        &sessions,
        &queues,
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    )
    .await;
    let ServerEvent::Notification {
        notification_type,
        message,
        ..
    } = events
        .try_recv()
        .expect("silent lifecycle must reach attached client")
    else {
        panic!("expected lifecycle notification");
    };
    assert!(
        matches!(notification_type, NotificationType::Message { scope: Some(scope), .. } if scope == "background_activity")
    );
    let completed = crate::message::parse_background_task_notification_markdown(&message).unwrap();
    assert_eq!(completed.task_id, task.task_id);
    assert!(
        events.try_recv().is_err(),
        "silent completion must not request wake"
    );
    assert!(queues.read().await.is_empty());
}

/// Dispatch a waking completion for `session` and return what the stub
/// `t3` recorded: one `args | stdin` record per post, `None` if none ran.
/// The seam is the T3 binary the session's recorded env names.
async fn dispatch_with_t3_stub(
    session: &str,
    t3_env: &[(&str, &str)],
    members: HashMap<String, SwarmMember>,
) -> Option<String> {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("t3.sh");
    let out = dir.path().join("posts");
    // The record keeps no test-only keys, so the output path is baked in.
    std::fs::write(
        &script,
        format!(
            "{{ printf '%s ' \"$@\"; printf '| '; cat; printf '\\n'; }} >> '{}'\n",
            out.display()
        ),
    )
    .unwrap();
    let mut env: HashMap<String, String> = t3_env
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    env.extend([
        ("T3_ACP_MCP_NODE".into(), "/bin/sh".into()),
        ("T3_ACP_MCP_ENTRYPOINT".into(), script.display().to_string()),
    ]);
    crate::session_env::record_t3_host_env(session, &env);
    let task = crate::bus::BackgroundTaskCompleted {
        task_id: format!("{session}-task"),
        tool_name: "bash".into(),
        display_name: None,
        session_id: session.into(),
        status: crate::bus::BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done".into(),
        output_file: "task.output".into(),
        duration_secs: 1.0,
        notify: true,
        wake: true,
    };
    let (swarm_tx, _) = broadcast::channel(8);
    dispatch_background_task_completion(
        &task,
        &Arc::new(super::super::session_manager::SessionManager::new()),
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(members)),
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    )
    .await;
    // The post runs detached; dispatch returns after starting it or not.
    let post = DETACHED_T3_POSTS.lock().unwrap().remove(session);
    if let Some(post) = post {
        post.await.expect("the detached post must not panic");
    }
    crate::session_env::record_t3_host_env(session, &HashMap::new());
    std::fs::read_to_string(&out).ok()
}

fn attached_member(
    session: &str,
    event_tx: tokio::sync::mpsc::UnboundedSender<ServerEvent>,
) -> SwarmMember {
    SwarmMember {
        session_id: session.into(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: None,
        swarm_enabled: true,
        status: "idle".into(),
        detail: None,
        task_label: None,
        friendly_name: None,
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".into(),
        joined_at: std::time::Instant::now(),
        last_status_change: std::time::Instant::now(),
        is_headless: false,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: Default::default(),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn undelivered_completion_posts_once_to_recorded_t3_thread() {
    let posts = dispatch_with_t3_stub(
        "t3-post-detached",
        &[("T3CODE_THREAD_ID", "thread-detached")],
        HashMap::new(),
    )
    .await
    .expect("completion must be posted to the T3 thread");
    // The stdin markdown spans lines: count posts by their arguments.
    assert_eq!(posts.matches("thread send ").count(), 1, "{posts}");
    assert!(
        posts.starts_with("thread send thread-detached - | "),
        "{posts}"
    );
    assert!(posts.contains("t3-post-detached-task"), "{posts}");
}

#[cfg(unix)]
#[tokio::test]
async fn undelivered_completion_without_t3_thread_is_not_posted() {
    assert_eq!(
        dispatch_with_t3_stub("t3-post-no-thread", &[], HashMap::new()).await,
        None
    );
    assert_eq!(
        dispatch_with_t3_stub(
            "t3-post-empty-thread",
            &[("T3CODE_THREAD_ID", "")],
            HashMap::new()
        )
        .await,
        None
    );
}

#[cfg(unix)]
#[tokio::test]
async fn attached_client_gets_completion_without_t3_post() {
    let session = "t3-post-attached";
    let (event_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let posts = dispatch_with_t3_stub(
        session,
        &[("T3CODE_THREAD_ID", "thread-attached")],
        HashMap::from([(session.to_string(), attached_member(session, event_tx))]),
    )
    .await;
    assert_eq!(posts, None);
    let Some(ServerEvent::Notification { message, .. }) = events.recv().await else {
        panic!("attached client must get the completion");
    };
    assert!(message.contains("t3-post-attached-task"));
}

#[tokio::test]
async fn swarm_todo_statuses_include_items_outside_detail_window() {
    let (event_tx, _) = tokio::sync::mpsc::unbounded_channel();
    let member = SwarmMember {
        session_id: "worker".into(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: None,
        swarm_enabled: true,
        status: "running".into(),
        detail: None,
        task_label: None,
        friendly_name: None,
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".into(),
        joined_at: std::time::Instant::now(),
        last_status_change: std::time::Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: Default::default(),
    };
    let members = Arc::new(RwLock::new(HashMap::from([("worker".into(), member)])));
    let swarms = Arc::new(RwLock::new(HashMap::new()));
    let mut event = crate::bus::TodoEvent {
        session_id: "worker".into(),
        todos: (0..20)
            .map(|i| crate::todo::TodoItem {
                id: i.to_string(),
                content: format!("Step {i}"),
                status: "pending".into(),
                ..Default::default()
            })
            .collect(),
    };
    dispatch_swarm_todo_progress(&event, &members, &swarms).await;
    {
        let guard = members.read().await;
        let worker = &guard["worker"];
        assert_eq!(worker.todo_items.len(), SWARM_TODO_ITEMS_CAP);
        assert_eq!(worker.runtime.todo_statuses.len(), 20);
    }
    // Same counts and same capped detail snapshot, but a different status
    // outside the window must still reach clients.
    event.todos[19].status = "in_progress".into();
    dispatch_swarm_todo_progress(&event, &members, &swarms).await;
    assert_eq!(
        members.read().await["worker"].runtime.todo_statuses[19],
        "in_progress"
    );
    for todo in &mut event.todos {
        todo.requires_user_auth = Some(crate::todo::TodoUserAuth {
            reason: "Required data is permanently unavailable".into(),
        });
    }
    dispatch_swarm_todo_progress(&event, &members, &swarms).await;
    {
        let members = members.read().await;
        let runtime = &members["worker"].runtime;
        assert!(
            runtime
                .todo_statuses
                .iter()
                .all(|s| s == "requires_user_auth")
        );
        assert!(
            runtime
                .todo_blocked_reason
                .as_deref()
                .unwrap()
                .contains("Required data is permanently unavailable")
        );
        assert_eq!(members["worker"].todo_items[0].status, "requires_user_auth");
    }
    event.todos[19].requires_user_auth = None;
    dispatch_swarm_todo_progress(&event, &members, &swarms).await;
    assert!(
        members.read().await["worker"]
            .runtime
            .todo_blocked_reason
            .is_none(),
        "independent in-progress work prevents a worker-wide pause"
    );
}

fn tool(id: &str, intent: &str, status: ToolStatus) -> ToolEvent {
    ToolEvent {
        session_id: "worker".into(),
        message_id: "message".into(),
        tool_call_id: id.into(),
        tool_name: "bash".into(),
        status,
        intent: Some(intent.into()),
        title: None,
    }
}

#[test]
fn active_todo_keeps_last_three_tool_intents_and_updates_status_in_place() {
    let mut items = vec![crate::protocol::SwarmTodoItem {
        content: "test token refresh flow".into(),
        status: "in_progress".into(),
        tool_intents: Vec::new(),
    }];

    for id in ["one", "two", "three", "four"] {
        assert!(update_active_todo_tool(
            &mut items,
            &tool(id, &format!("intent {id}"), ToolStatus::Running),
        ));
    }
    let intents = &items[0].tool_intents;
    assert_eq!(intents.len(), 3);
    assert_eq!(intents[0].tool_call_id, "two");
    assert_eq!(intents[2].tool_call_id, "four");

    assert!(update_active_todo_tool(
        &mut items,
        &tool("four", "intent four", ToolStatus::Completed),
    ));
    assert_eq!(items[0].tool_intents.len(), 3);
    assert_eq!(items[0].tool_intents[2].status, "completed");
}

#[test]
fn tool_intent_is_ignored_without_an_active_todo() {
    let mut items = vec![crate::protocol::SwarmTodoItem {
        content: "done".into(),
        status: "completed".into(),
        tool_intents: Vec::new(),
    }];
    assert!(!update_active_todo_tool(
        &mut items,
        &tool("one", "irrelevant", ToolStatus::Running),
    ));
    assert!(items[0].tool_intents.is_empty());
}

#[test]
fn batch_progress_updates_the_correlated_active_tool() {
    let mut items = vec![crate::protocol::SwarmTodoItem {
        content: "run targeted tests".into(),
        status: "in_progress".into(),
        tool_intents: vec![crate::protocol::SwarmToolIntent {
            tool_call_id: "batch-1".into(),
            tool_name: "batch".into(),
            intent: "Run targeted authentication tests".into(),
            status: "running".into(),
            progress: None,
        }],
    }];
    let progress = BatchProgress {
        session_id: "worker".into(),
        tool_call_id: "batch-1".into(),
        completed: 27,
        total: 43,
        last_completed: Some("read".into()),
        running: Vec::new(),
        subcalls: Vec::new(),
    };

    assert!(update_active_todo_batch_progress(&mut items, &progress));
    let captured = items[0].tool_intents[0]
        .progress
        .as_ref()
        .expect("progress captured");
    assert_eq!((captured.current, captured.total), (27, 43));
    assert!(!update_active_todo_batch_progress(&mut items, &progress));
}
