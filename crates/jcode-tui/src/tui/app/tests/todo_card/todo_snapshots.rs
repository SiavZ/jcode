// Purpose: Apply remote, resumed and worker task snapshots before and after history arrives.
// Invariants: Prefer current session data, clear disabled payloads and avoid reading local tasks for remote cards.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/todo_card/todo_snapshots.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn remote_todos_render_and_refresh_without_reading_local_todos() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("cloud-todos-test".into());
    let payload = |status: &str| {
        serde_json::json!({
        "todos": [{"id":"cloud-only", "content":"Remote task", "priority":"high", "status":status}],
        "plan": {}, "goals": []
    }).to_string()
    };
    app.receive_remote_todos("cloud-todos-test".into(), payload("pending"));
    app.toggle_todo_card();
    let card = app
        .display_messages
        .iter()
        .find(|m| m.role == "todos")
        .unwrap();
    assert!(card.content.contains("Remote task"));
    app.receive_remote_todos("cloud-todos-test".into(), payload("completed"));
    let card = app
        .display_messages
        .iter()
        .find(|m| m.role == "todos")
        .unwrap();
    assert!(card.content.contains("completed"));
    app.set_todos_view_enabled(true, true);
    assert!(app.todos_view_markdown.contains("Remote task"));

    // Late replies and cached state from the old session must not leak.
    app.remote_session_id = Some("another-cloud-session".into());
    app.receive_remote_todos("cloud-todos-test".into(), payload("pending"));
    app.refresh_todo_card_if_needed();
    let card = app
        .display_messages
        .iter()
        .find(|m| m.role == "todos")
        .unwrap();
    assert!(!card.content.contains("Remote task"));
}

#[test]
fn pinned_todos_payload_stays_empty_when_config_off() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin_guard = PinTodosEnvGuard::disable();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    crate::todo::save_todos(&session_id, &[pinned_band_todo("t1", "pin me", "pending")]).unwrap();

    // display.pin_todos defaults to false: no payload, no redraw churn.
    assert!(!app.refresh_pinned_todos_if_needed());
    assert!(app.pinned_todos_payload_ref().is_none());

    let _ = crate::todo::save_todos(&session_id, &[]);
}

#[test]
fn pinned_todos_render_before_resumed_server_history() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    crate::todo::save_todos(
        &session_id,
        &[pinned_band_todo(
            "resume-first-frame",
            "Resumed pinned task",
            "pending",
        )],
    )
    .unwrap();
    let startup_started = std::time::Instant::now();
    let resumed = App::new_for_remote(Some(session_id.clone()));
    assert!(
        resumed
            .pinned_todos_payload_ref()
            .expect("startup constructor seeds pinned todos without server History")
            .contains("Resumed pinned task")
    );
    eprintln!(
        "resume pinned todos ready in {:?} without server History",
        startup_started.elapsed()
    );
    app.is_remote = true;
    app.remote_session_id = None;
    app.resume_session_id = Some(session_id.clone());
    app.onboarding_flow = None;
    app.onboarding_startup_checked = true;
    app.push_display_message(crate::tui::DisplayMessage::system("Resumed transcript"));

    // This is the startup seed, before any server History or polling tick.
    app.refresh_pinned_todos_now();
    assert!(
        app.pinned_todos_payload_ref()
            .unwrap()
            .contains("Resumed pinned task")
    );
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| crate::tui::ui::draw(frame, &app))
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("Resumed pinned task"), "{text}");
    assert!(
        !app.refresh_pinned_todos_if_needed(),
        "unchanged state stays throttled"
    );
    crate::todo::save_todos(&session_id, &[]).unwrap();
}

#[test]
fn pinned_todos_session_switch_bypasses_previous_snapshot_and_throttle() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    crate::todo::save_todos(
        &session_id,
        &[pinned_band_todo("new-task", "New session task", "pending")],
    )
    .unwrap();
    app.is_remote = true;
    app.remote_session_id = Some("previous-todo-session".into());
    app.receive_remote_todos(
        "previous-todo-session".into(),
        serde_json::json!({
            "todos": [pinned_band_todo("old-task", "Previous session task", "pending")],
            "plan": {}, "goals": []
        })
        .to_string(),
    );
    app.remote_todos_requested_at = Some(std::time::Instant::now());
    assert!(
        app.pinned_todos_payload_ref()
            .unwrap()
            .contains("Previous session task")
    );

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _runtime_guard = runtime.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let history = serde_json::from_value(serde_json::json!({
        "type": "history", "id": 1, "session_id": session_id,
        "messages": [], "mcp_servers": [], "skills": [], "all_sessions": []
    }))
    .unwrap();
    app.handle_server_event(history, &mut remote);
    assert!(app.remote_todos_payload.is_none());
    assert!(app.remote_todos_requested_at.is_none());
    let payload = app
        .pinned_todos_payload_ref()
        .expect("new session todos loaded during History");
    assert!(payload.contains("New session task"));
    assert!(!payload.contains("Previous session task"));
    crate::todo::save_todos(&session_id, &[]).unwrap();
}

#[test]
fn pushed_worker_todos_update_the_short_card_completion_count() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    let session_id = "live-todo-count".to_string();
    app.is_remote = true;
    app.remote_session_id = Some(session_id.clone());
    let mut task = pinned_band_todo("inspect", "Inspect parser", "in_progress");
    task.stage = Some(1);
    task.group = Some("Parser lane".into());
    task.assigned_to = Some("worker".into());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    for (status, count) in [("in_progress", "0/1"), ("completed", "1/1")] {
        task.status = status.into();
        app.handle_server_event(
            crate::protocol::ServerEvent::Todos {
                session_id: session_id.clone(),
                payload: serde_json::json!({"todos": [&task], "plan": {}, "goals": []}).to_string(),
                pushes: true,
            },
            &mut remote,
        );
        let rows = crate::tui::ui::viewport::pinned_todo_band(&app, 42, 4, 0).card;
        assert!(rows[0].to_string().contains(&format!("Todos {count}")));
    }
}

#[test]
fn pinned_todos_payload_refreshes_and_clears_with_config_and_todos() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();

    // No todos yet: enabled but nothing to pin.
    app.refresh_pinned_todos_now();
    assert!(app.pinned_todos_payload_ref().is_none());

    crate::todo::save_todos(&session_id, &[pinned_band_todo("t1", "pin me", "pending")]).unwrap();
    app.refresh_pinned_todos_now();
    let payload = app
        .pinned_todos_payload_ref()
        .expect("payload populated when enabled with todos");
    assert!(payload.contains("pin me"));

    // Unchanged todos within the throttle window: no redraw.
    assert!(!app.refresh_pinned_todos_if_needed());

    // Todos cleared: payload clears too.
    crate::todo::save_todos(&session_id, &[]).unwrap();
    app.refresh_pinned_todos_now();
    assert!(app.pinned_todos_payload_ref().is_none());
}
