// Purpose: Render sticky prompts, stage grids and live workers alongside the pinned task band.
// Invariants: Use the available width, suppress duplicate widget and tool rows and retain the obsolete control test's ignore marker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_scroll_content.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn session_todos_and_swarm_plan_are_not_info_widget_data() {
    let _env_lock = crate::storage::lock_test_env();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    let content = "PLAN_INFO_MUST_NOT_APPEAR";
    crate::todo::save_todos(
        &session_id,
        &[pinned_band_todo("t1", content, "in_progress")],
    )
    .unwrap();
    // The private list remains available to transcript cards and tools.
    assert_eq!(
        crate::todo::load_todos(&session_id).unwrap()[0].content,
        content
    );
    app.toggle_todo_card();
    assert!(
        app.display_messages
            .iter()
            .any(|message| { message.role == "todos" && message.content.contains(content) })
    );
    let assert_no_plan = |app: &App| {
        let info = app.info_widget_data();
        assert!(!format!("{info:?}").contains(content));
        assert!(
            info.available_widgets()
                .iter()
                .all(|kind| { !matches!(kind.as_str(), "todos" | "plan") })
        );
    };
    assert_no_plan(&app);
    app.swarm_enabled = true;
    app.swarm_plan_items = vec![crate::plan::PlanItem {
        id: "task-1".into(),
        content: content.into(),
        status: "running".into(),
        priority: "high".into(),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
    }];
    assert_no_plan(&app);
    assert_eq!(app.swarm_plan_items[0].content, content);
    crate::todo::save_todos(&session_id, &[]).unwrap();
    invalidate_todos_cache(&session_id);
}

#[test]
fn pinned_todos_are_omitted_from_info_widgets() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin = PinTodosEnvGuard::enable();
    let app = create_test_app();
    let session_id = app.session.id.clone();
    crate::todo::save_todos(
        &session_id,
        &[pinned_band_todo("t1", "only in pinned band", "pending")],
    )
    .unwrap();

    let info = app.info_widget_data();
    assert!(
        info.available_widgets()
            .iter()
            .all(|kind| !matches!(kind.as_str(), "todos" | "plan"))
    );
    assert!(!format!("{info:?}").contains("only in pinned band"));

    crate::todo::save_todos(&session_id, &[]).unwrap();
}

#[test]
fn pinned_todos_hide_todo_tool_messages_from_the_transcript() {
    let _env_lock = crate::storage::lock_test_env();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    crate::todo::save_todos(
        &session_id,
        &[pinned_band_todo("pinned", "PINNED_ONLY", "in_progress")],
    )
    .unwrap();
    app.refresh_pinned_todos_now();
    app.display_messages = vec![
        DisplayMessage::tool(
            "duplicate todo transcript card",
            crate::message::ToolCall {
                id: "todo-tool".to_string(),
                name: "todo".to_string(),
                input: serde_json::json!({"todos": []}),
                intent: None,
                thought_signature: None,
            },
        ),
        DisplayMessage::tool(
            "ordinary tool remains visible",
            crate::message::ToolCall {
                id: "read-tool".to_string(),
                name: "read".to_string(),
                input: serde_json::json!({"file_path": "README.md"}),
                intent: None,
                thought_signature: None,
            },
        ),
    ];
    app.bump_display_messages_version();
    app.session.short_name = Some("test".to_string());
    let backend = ratatui::backend::TestBackend::new(80, 40);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let transcript = render_and_snap(&app, &mut terminal);
    assert!(!transcript.contains("duplicate todo transcript card"));
    assert!(transcript.contains("PINNED_ONLY"), "{transcript}");
    let _ = crate::todo::save_todos(&session_id, &[]);
}

#[test]
fn pinned_todo_band_renders_below_sticky_prompt_without_separator() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    crate::todo::save_todos(
        &session_id,
        &[pinned_band_todo("t1", "pinned band item", "in_progress")],
    )
    .unwrap();
    app.refresh_pinned_todos_now();
    assert!(app.pinned_todos_payload_ref().is_some());

    app.display_messages = vec![
        DisplayMessage {
            role: "user".to_string(),
            content: "kick off the work".to_string(),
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
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(60, 16);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");

    app.auto_scroll_paused = true;
    let top_text = render_and_snap(&app, &mut terminal);
    assert!(
        top_text
            .lines()
            .take(6)
            .any(|row| row.contains("pinned band item")),
        "pinned todo should remain visible at the top of scrollback, got:\n{}",
        top_text
    );

    app.auto_scroll_paused = false;
    let text = render_and_snap(&app, &mut terminal);

    let first_rows = text.lines().take(6).collect::<Vec<_>>();
    let prompt_row = first_rows
        .iter()
        .position(|row| row.contains("kick off the work"))
        .expect("sticky prompt should be visible");
    let todo_row = first_rows
        .iter()
        .position(|row| row.contains("pinned band item"))
        .expect("pinned todo should be visible");
    assert!(
        prompt_row < todo_row,
        "pinned todo band should render below the sticky prompt, got:\n{}",
        text
    );
    assert!(
        !first_rows
            .iter()
            .filter(|row| !row.contains('╭') && !row.contains('╰'))
            .any(|row| row.contains("────")),
        "pinned todo band should not render a horizontal separator outside its border, got:\n{}",
        text
    );

    let _ = crate::todo::save_todos(&session_id, &[]);
}

#[test]
fn pinned_todo_band_uses_full_width_on_wide_terminals() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    let long_item = format!("wide pinned item {} END", "x".repeat(140));
    crate::todo::save_todos(
        &session_id,
        &[pinned_band_todo("t1", &long_item, "in_progress")],
    )
    .unwrap();
    app.refresh_pinned_todos_now();

    let width = 200u16;
    let band = crate::tui::ui::viewport::pinned_todo_band(&app, width, 40, 0);
    let row = band
        .card
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .find(|row| row.contains("wide pinned item"))
        .expect("pinned todo item row");
    assert!(
        row.contains("END"),
        "pinned todo should use the full terminal width instead of the inline card width cap, got: {row:?}"
    );

    let _ = crate::todo::save_todos(&session_id, &[]);
}

#[test]
fn pinned_band_shows_stage_grid_and_live_swarm_agents_end_to_end() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    app.swarm_enabled = true;
    let session_id = app.session.id.clone();
    let mut a = pinned_band_todo("a", "stage one alpha", "in_progress");
    a.stage = Some(1);
    a.group = Some("alpha lane".into());
    a.assigned_to = Some("session_skunk_1792409785894_1068c05fb6cec63b".into());
    let mut b = pinned_band_todo("b", "stage one beta", "completed");
    b.stage = Some(1);
    b.group = Some("beta lane".into());
    b.assigned_to = Some("session_raccoon_1792409785942_de9eb8af240e42b7".into());
    let mut c = pinned_band_todo("c", "stage two gamma", "pending");
    c.stage = Some(2);
    crate::todo::save_todos(&session_id, &[a, b, c]).unwrap();

    // Live member status exactly as the server sends it.
    app.remote_swarm_members = vec![
        serde_json::from_value(serde_json::json!({
            "session_id": "session_skunk_1792409785894_1068c05fb6cec63b",
            "friendly_name": "skunk", "status": "running", "status_age_secs": 7,
            "report_back_to_session_id": session_id,
            "todo_items": [{"content": "count", "status": "in_progress",
                "tool_intents": [{"tool_name": "bash", "intent": "counting to 40", "status": "running"}]}]
        }))
        .unwrap(),
        serde_json::from_value(serde_json::json!({
            "session_id": "session_raccoon_1792409785942_de9eb8af240e42b7",
            "friendly_name": "raccoon", "status": "completed",
            "report_back_to_session_id": session_id
        }))
        .unwrap(),
    ];
    app.refresh_pinned_todos_now();
    app.pinned_todos_expanded = true;
    app.display_messages = vec![DisplayMessage {
        role: "user".to_string(),
        content: "run the plan".to_string(),
        tool_calls: vec![],
        duration_secs: None,
        title: None,
        tool_data: None,
    }];
    app.bump_display_messages_version();
    app.status = ProcessingStatus::Idle;

    for width in [140u16, 100] {
        let backend = ratatui::backend::TestBackend::new(width, 20);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let text = render_and_snap(&app, &mut terminal);
        let band: Vec<&str> = text.lines().take(12).collect();
        let joined = band.join("\n");
        assert!(
            joined.contains("1 ●●") && joined.contains("2 ○"),
            "phase pips at {width}:\n{text}"
        );
        let alpha = band
            .iter()
            .find(|row| row.contains("alpha lane 🦨"))
            .unwrap_or_else(|| panic!("missing alpha lane at {width}: {text}"));
        assert!(
            alpha.contains("alpha lane 🦨"),
            "lane row at {width}:\n{text}"
        );
        let beta = band
            .iter()
            .find(|row| row.contains("beta lane 🦝"))
            .unwrap_or_else(|| panic!("missing beta lane at {width}: {text}"));
        assert!(
            beta.contains("beta lane 🦝"),
            "lane row at {width}:\n{text}"
        );
        let prompt = text
            .lines()
            .position(|row| row.trim_start().starts_with("2>"))
            .unwrap();
        let activity = text
            .lines()
            .position(|row| row.contains("counting to 40"))
            .unwrap();
        assert!(
            activity > prompt,
            "live worker activity must be below the prompt:\n{text}"
        );
    }

    // Activity changes trigger a redraw of the band.
    app.remote_swarm_members[0].status = "failed".into();
    app.refresh_pinned_todos_now();
    assert!(
        app.pinned_todos_payload_ref()
            .unwrap()
            .contains("\"failed\"")
    );
    let _ = crate::todo::save_todos(&session_id, &[]);
}

#[test]
#[ignore = "obsolete since 92fc0d019 retired inline swarm controls; needs rewrite for dedicated swarm page"]
fn pinned_todo_live_status_is_full_width_without_passive_gallery() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let mut app = create_test_app();
    let mut item = pinned_band_todo("a", "Verify live status", "in_progress");
    item.stage = Some(1);
    item.group = Some("validation".into());
    item.assigned_to = Some("session_fox_1700000000".into());
    crate::todo::save_todos(&app.session.id, &[item]).unwrap();
    app.remote_swarm_members =
        vec![
        serde_json::from_value(serde_json::json!({
            "session_id":"session_fox_1700000000", "friendly_name":"fox", "status":"running",
            "runtime":{"live_status":{"phase":"running_tool", "elapsed_ms":12300,
                "input_tokens":12345,"output_tokens":456,"connection_type":"https/sse",
                "tool_name":"bash","tool_intent":"Verify live status"}}
        })).unwrap(),
        serde_json::from_value(serde_json::json!({
            "session_id":"session_raccoon_1700000001", "friendly_name":"raccoon", "status":"running"
        })).unwrap(),
    ];
    app.refresh_pinned_todos_now();
    let (rows, _) = crate::tui::ui::viewport::pinned_todo_band_lines(&app, 160, 40);
    let text = rows
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("↑12k ↓456") && !text.contains("https") && text.contains("12s"),
        "{text}"
    );
    assert!(
        !text.contains('🦝'),
        "Unassigned passive gallery must not appear: {text}"
    );
    assert!(rows.iter().all(|row| row.width() <= 160));
    // Focus remains a separate interactive control surface, not a second passive list.
    app.swarm_enabled = true;
    app.debug_force_inline_gallery = true;
    app.swarm_panel_focused = true;
    let backend = ratatui::backend::TestBackend::new(160, 40);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    let focused = render_and_snap(&app, &mut terminal);
    assert!(
        focused.contains('🦝'),
        "Focused worker navigation must remain available: {focused}"
    );
    crate::todo::save_todos(&app.session.id, &[]).unwrap();
}

#[test]
fn debug_inject_todos_preserves_role_and_renders_fixture() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let mut app = create_test_app();
    let payload = serde_json::json!({"todos":[{"id":"debug", "content":"Authorize", "status":"pending", "priority":"high", "requires_user_auth":{"reason":"Only the owner can approve"}}]});
    let response = app.handle_debug_command(&format!("inject:todos:{payload}"));
    assert!(
        response.starts_with("OK: injected todos message"),
        "{response}"
    );
    let message = app.display_messages.last().unwrap();
    assert_eq!(message.role, "todos");
    assert_eq!(message.title.as_deref(), Some("Todos"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&message.content).unwrap(),
        payload
    );
    let backend = ratatui::backend::TestBackend::new(120, 40);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    let text = render_and_snap(&app, &mut terminal);
    assert!(
        text.contains("✋") && text.contains("Needs your login"),
        "{text}"
    );
}
