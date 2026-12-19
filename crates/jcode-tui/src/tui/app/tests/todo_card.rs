// Purpose: Exercise SSH history, card toggling, panel commands and goal refresh and supply pinned task frames.
// Invariants: Isolate SSH cases in child processes, keep one current card and restore pin settings on drop.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_scroll_content.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/background_rows.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_hit_testing.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_snapshots.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── external: libtest [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_session_todo_mouse.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/clear_view_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_hit_testing.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_snapshots.rs
// └── crates/jcode-tui/src/tui/app/tests/todo_live_worker_lane_tests.rs
// Tests for the inline chat todo card (`/todos` command + todo-card hotkey).

#[test]
fn ssh_pinned_todos_arrive_before_history_and_survive_it() {
    if super::commands_dispatch::ssh_test_runs_in_child(
        "ssh_pinned_todos_arrive_before_history_and_survive_it",
    ) {
        return;
    }
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = None;
    app.resume_session_id = Some("remote-early-todos".into());
    app.onboarding_flow = None;
    app.onboarding_startup_checked = true;
    crate::todo::save_todos(
        "remote-early-todos",
        &[pinned_band_todo(
            "local",
            "Unrelated local todo must not leak",
            "pending",
        )],
    )
    .unwrap();
    app.refresh_pinned_todos_now();
    assert!(app.pinned_todos_payload_ref().is_none());
    let payload = serde_json::json!({
        "todos": [pinned_band_todo("remote", "Authoritative early remote task", "pending")],
        "plan": {}, "goals": []
    })
    .to_string();
    app.receive_remote_todos("wrong-remote-session".into(), payload.clone());
    assert!(app.remote_todos_payload.is_none());
    let started = std::time::Instant::now();
    app.receive_remote_todos("remote-early-todos".into(), payload);
    assert!(
        app.remote_session_id.is_none(),
        "todo snapshot must not claim the connection's session"
    );
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    let text = render_and_snap(&app, &mut terminal);
    assert!(text.contains("Authoritative early remote task"), "{text}");
    assert!(!text.contains("Unrelated local todo"), "{text}");
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    eprintln!(
        "authoritative pre-History todo rendered in {:?}",
        started.elapsed()
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _runtime_guard = runtime.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let history = serde_json::from_value(serde_json::json!({
        "type": "history", "id": 1, "session_id": "remote-early-todos",
        "messages": [], "mcp_servers": [], "skills": [], "all_sessions": []
    }))
    .unwrap();
    app.handle_server_event(history, &mut remote);
    assert!(app.remote_todos_payload.is_some());
    assert!(
        app.pinned_todos_payload_ref()
            .unwrap()
            .contains("Authoritative early remote task")
    );
    // An old payload must still be rejected after the session is established.
    app.receive_remote_todos("wrong-remote-session".into(), "{}".into());
    assert!(
        app.pinned_todos_payload_ref()
            .unwrap()
            .contains("Authoritative early remote task")
    );
    crate::todo::save_todos("remote-early-todos", &[]).unwrap();
}

#[test]
fn ssh_todos_command_renders_remote_card() {
    if super::commands_dispatch::ssh_test_runs_in_child("ssh_todos_command_renders_remote_card") {
        return;
    }
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("remote-render-test".into());
    assert!(super::commands_dispatch::dispatch_local_command(
        &mut app, "/todos"
    ));
    assert!(app.remote_todos_refresh_due());
    assert!(
        !app.remote_todos_refresh_due(),
        "refresh requests are throttled"
    );
    app.receive_remote_todos("remote-render-test".into(), serde_json::json!({
        "todos": [{"id":"remote-task", "content":"Cloud todo visible", "priority":"high", "status":"pending"}],
        "plan": {}, "goals": []
    }).to_string());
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
    assert!(text.contains("Cloud todo visible"), "{text}");
    assert!(!text.contains("unavailable in SSH"), "{text}");
}

#[test]
fn todos_command_requires_a_token_boundary() {
    let mut app = create_test_app();
    assert!(!super::todos_view::handle_todos_view_command(
        &mut app,
        "/todos-custom-skill"
    ));
}

#[test]
fn toggle_todo_card_pushes_then_dismisses_trailing_card() {
    let mut app = create_test_app();
    assert!(!app.display_messages.iter().any(|m| m.role == "todos"));

    app.toggle_todo_card();
    assert_eq!(
        app.display_messages
            .iter()
            .filter(|m| m.role == "todos")
            .count(),
        1
    );
    assert_eq!(
        app.display_messages.last().map(|m| m.role.as_str()),
        Some("todos")
    );

    // Toggling again while the card is the trailing message dismisses it.
    app.toggle_todo_card();
    assert!(!app.display_messages.iter().any(|m| m.role == "todos"));
}

#[test]
fn toggle_todo_card_moves_stale_card_to_bottom_instead_of_stacking() {
    let mut app = create_test_app();
    app.toggle_todo_card();
    app.push_display_message(DisplayMessage::system("later activity".to_string()));

    // Card exists but is no longer trailing: toggling re-shows at the bottom.
    app.toggle_todo_card();
    let card_count = app
        .display_messages
        .iter()
        .filter(|m| m.role == "todos")
        .count();
    assert_eq!(card_count, 1, "the transcript keeps at most one todo card");
    assert_eq!(
        app.display_messages.last().map(|m| m.role.as_str()),
        Some("todos")
    );
}

#[test]
fn todos_command_defaults_to_card_and_panel_subcommand_keeps_side_panel() {
    let mut app = create_test_app();

    assert!(super::commands::handle_session_command(&mut app, "/todos"));
    assert!(app.display_messages.iter().any(|m| m.role == "todos"));
    assert!(!app.todos_view_enabled());

    assert!(super::commands::handle_session_command(
        &mut app,
        "/todos panel"
    ));
    assert!(app.todos_view_enabled());

    assert!(super::commands::handle_session_command(
        &mut app,
        "/todos off"
    ));
    assert!(!app.todos_view_enabled());
}

#[test]
fn todo_alias_shows_card() {
    let mut app = create_test_app();
    assert!(super::commands::handle_session_command(&mut app, "/todo"));
    assert!(app.display_messages.iter().any(|m| m.role == "todos"));
}

#[test]
fn refresh_todo_card_updates_content_when_todos_change() {
    let _env_lock = crate::storage::lock_test_env();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();

    let todo = |content: &str, status: &str| crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        id: "t1".to_string(),
        content: content.to_string(),
        status: status.to_string(),
        priority: "high".to_string(),
        group: None,
        confidence: Some(crate::todo::ConfidenceState::Plausible),
        completion_confidence: None,
        confidence_history: Vec::new(),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
        stage: None,
        details: None,
    };

    crate::todo::save_todos(&session_id, &[todo("write the card", "pending")]).unwrap();
    app.toggle_todo_card();
    let card = app
        .display_messages
        .iter()
        .find(|m| m.role == "todos")
        .expect("todo card pushed");
    assert!(card.content.contains("write the card"));
    assert!(card.content.contains("\"goals\""));

    // Unchanged todos: refresh is a no-op.
    assert!(!app.refresh_todo_card_if_needed());

    crate::todo::save_todos(&session_id, &[todo("write the card", "completed")]).unwrap();
    assert!(app.refresh_todo_card_if_needed());
    let card = app
        .display_messages
        .iter()
        .find(|m| m.role == "todos")
        .expect("todo card still present");
    assert!(card.content.contains("completed"));

    // Cleanup the persisted todo file for this throwaway session.
    let _ = crate::todo::save_todos(&session_id, &[]);
}

#[test]
fn refresh_todo_card_updates_content_when_goal_scores_change() {
    let _env_lock = crate::storage::lock_test_env();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    let todos = [crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        id: "t1".to_string(),
        content: "render scores".to_string(),
        status: "in_progress".to_string(),
        priority: "high".to_string(),
        group: None,
        confidence: Some(crate::todo::ConfidenceState::Plausible),
        completion_confidence: None,
        confidence_history: Vec::new(),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
        stage: None,
        details: None,
    }];
    let goal = |state| crate::todo::TodoGoal {
        group: None,
        closed_feedback_loop: Some(state),
        feedback_loop: Some("inspect the frame".to_string()),
        delivery_state: Some(crate::todo::DeliveryState::PartiallyDelivered),
        ..Default::default()
    };

    let plan = crate::todo::TodoPlan {
        user_intention: Some("keep the plan state visible".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Partial),
        ..Default::default()
    };

    crate::todo::save_todos(&session_id, &todos).unwrap();
    crate::todo::save_goals(&session_id, &[goal(crate::todo::FeedbackLoopState::Usable)]).unwrap();
    crate::todo::save_plan(&session_id, &plan).unwrap();
    app.toggle_todo_card();
    let card = app
        .display_messages
        .iter()
        .find(|message| message.role == "todos")
        .expect("todo card pushed");
    assert!(card.content.contains("\"closed_feedback_loop\":\"usable\""));
    assert!(
        card.content
            .contains("\"understands_user_intent\":\"partial\"")
    );

    crate::todo::save_goals(&session_id, &[goal(crate::todo::FeedbackLoopState::Strong)]).unwrap();
    assert!(app.refresh_todo_card_if_needed());
    let card = app
        .display_messages
        .iter()
        .find(|message| message.role == "todos")
        .expect("todo card still present");
    assert!(card.content.contains("\"closed_feedback_loop\":\"strong\""));

    let _ = crate::todo::save_todos(&session_id, &[]);
    let _ = crate::todo::save_goals(&session_id, &[]);
    let _ = crate::todo::save_plan(&session_id, &crate::todo::TodoPlan::default());
}

/// Simple todo used by the pinned-band tests.
fn pinned_band_todo(id: &str, content: &str, status: &str) -> crate::todo::TodoItem {
    crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        id: id.to_string(),
        content: content.to_string(),
        status: status.to_string(),
        priority: "high".to_string(),
        group: None,
        confidence: Some(crate::todo::ConfidenceState::Plausible),
        completion_confidence: None,
        confidence_history: Vec::new(),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
        stage: None,
        details: None,
    }
}

/// RAII guard for the JCODE_PIN_TODOS env override used by the band tests.
struct PinTodosEnvGuard;

impl PinTodosEnvGuard {
    fn enable() -> Self {
        crate::env::set_var("JCODE_PIN_TODOS", "1");
        // jcode-base's config cache throttles env re-checks (the zero
        // interval under cfg!(test) applies only when jcode-base itself is
        // the crate under test), so force a reload or a sibling test's
        // JCODE_PIN_TODOS state leaks into this one for up to 500ms.
        crate::config::invalidate_config_cache();
        Self
    }

    fn disable() -> Self {
        crate::env::set_var("JCODE_PIN_TODOS", "0");
        crate::config::invalidate_config_cache();
        Self
    }
}

impl Drop for PinTodosEnvGuard {
    fn drop(&mut self) {
        crate::env::remove_var("JCODE_PIN_TODOS");
        // See enable(): flush the removal too, so later tests that expect
        // pin_todos off do not observe this test's stale cached config.
        crate::config::invalidate_config_cache();
    }
}

fn render_pinned_band_fixture(
    todos: &[crate::todo::TodoItem],
    width: u16,
    height: u16,
) -> (App, String) {
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    crate::todo::save_todos(&session_id, todos).unwrap();
    app.refresh_pinned_todos_now();
    assert!(app.pinned_todos_payload_ref().is_some());
    app.pinned_todos_expanded = false;
    app.display_messages = vec![
        DisplayMessage {
            role: "user".to_string(),
            content: "TRANSCRIPT_START marker".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
        DisplayMessage {
            role: "assistant".to_string(),
            content: App::build_scroll_test_content(0, 40, None),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = true;
    app.is_processing = false;
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let text = render_and_snap(&app, &mut terminal);
    let _ = crate::todo::save_todos(&session_id, &[]);
    (app, text)
}

#[path = "todo_card_additional_tests.rs"]
mod additional_resumed_local_snapshot_keeps_polling_so_card_does_not_go_stale;

#[path = "todo_card/background_rows.rs"]
mod background_rows;
#[path = "todo_card/pinned_layout.rs"]
mod pinned_layout;
#[path = "todo_card/todo_expansion.rs"]
mod todo_expansion;
#[path = "todo_card/todo_hit_testing.rs"]
mod todo_hit_testing;
#[path = "todo_card/todo_snapshots.rs"]
mod todo_snapshots;
