// Purpose: Exercise local session aliases, cached picker refresh, scroll momentum and resize handling.
// Invariants: Keep closed overlays closed and pending images intact through command submission.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_help.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/panel_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/session_catchup.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/session_picker_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01_runtime_mode_status.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/release_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: std [test]
// └── external: tokio [test]
#[path = "part_01/session_picker_actions.rs"]
mod session_picker_actions;
#[test]
fn slash_resume_opens_session_picker_overlay_locally() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    let _guard = runtime.enter();
    let mut app = create_test_app();

    app.input = "/resume".to_string();
    app.submit_input();

    assert!(app.session_picker_overlay.is_some());
    assert!(
        app.session_picker_overlay
            .as_ref()
            .expect("session picker overlay")
            .borrow()
            .search_active,
        "/resume should open the session picker directly in search mode"
    );
    assert_eq!(app.session_picker_mode, SessionPickerMode::Resume);
    assert!(app.pending_session_picker_load.is_some());
    assert!(app.input.is_empty());
}

#[test]
fn session_picker_cloud_warning_keeps_refresh_pending_and_survives_fresh() {
    use crate::tui::session_picker::{SessionListUpdate, SessionPicker};
    let mut app = create_test_app();
    app.session_picker_mode = SessionPickerMode::Resume;
    app.session_picker_overlay = Some(RefCell::new(SessionPicker::loading()));
    let (sender, receiver) = std::sync::mpsc::channel();
    app.pending_session_picker_load = Some(PendingSessionPickerLoad { receiver });
    let warning = "Cloud sessions could not be refreshed. Reopen /resume to retry.";
    sender
        .send(SessionListUpdate::CloudUnavailable(warning.into()))
        .unwrap();
    assert!(app.poll_session_picker_load());
    assert!(app.pending_session_picker_load.is_some());
    assert_eq!(
        app.session_picker_overlay
            .as_ref()
            .unwrap()
            .borrow()
            .cloud_warning
            .as_deref(),
        Some(warning)
    );
    sender
        .send(SessionListUpdate::Fresh(Ok((vec![], vec![]))))
        .unwrap();
    assert!(app.poll_session_picker_load());
    assert!(app.pending_session_picker_load.is_none());
    assert_eq!(
        app.session_picker_overlay
            .as_ref()
            .unwrap()
            .borrow()
            .cloud_warning
            .as_deref(),
        Some(warning)
    );
}

#[test]
fn session_picker_cloud_warning_does_not_reopen_closed_overlay() {
    use crate::tui::session_picker::SessionListUpdate;
    let mut app = create_test_app();
    app.session_picker_mode = SessionPickerMode::Resume;
    let (sender, receiver) = std::sync::mpsc::channel();
    app.pending_session_picker_load = Some(PendingSessionPickerLoad { receiver });
    sender
        .send(SessionListUpdate::CloudUnavailable(
            "Reopen /resume to retry.".into(),
        ))
        .unwrap();
    assert!(!app.poll_session_picker_load());
    assert!(app.session_picker_overlay.is_none());
    assert!(app.pending_session_picker_load.is_some());
}

#[test]
fn session_picker_cached_update_keeps_fresh_refresh_pending() {
    use crate::tui::session_picker::{SessionListUpdate, SessionPicker};
    let mut app = create_test_app();
    app.session_picker_mode = SessionPickerMode::Resume;
    app.session_picker_overlay = Some(RefCell::new(SessionPicker::loading()));
    let (sender, receiver) = std::sync::mpsc::channel();
    app.pending_session_picker_load = Some(PendingSessionPickerLoad { receiver });

    sender
        .send(SessionListUpdate::Cached((vec![], vec![])))
        .unwrap();
    assert!(app.poll_session_picker_load());
    assert!(app.session_picker_overlay.is_some());
    assert!(app.pending_session_picker_load.is_some());
    assert!(!app.poll_session_picker_load());

    sender
        .send(SessionListUpdate::Fresh(Ok((vec![], vec![]))))
        .unwrap();
    assert!(app.poll_session_picker_load());
    assert!(app.session_picker_overlay.is_some());
    assert!(app.pending_session_picker_load.is_none());
}

#[test]
fn session_picker_closed_overlay_is_not_reopened_by_cached_or_fresh_results() {
    use crate::tui::session_picker::SessionListUpdate;
    let mut app = create_test_app();
    app.session_picker_mode = SessionPickerMode::Resume;
    app.session_picker_overlay = None;
    let (sender, receiver) = std::sync::mpsc::channel();
    app.pending_session_picker_load = Some(PendingSessionPickerLoad { receiver });

    sender
        .send(SessionListUpdate::Cached((vec![], vec![])))
        .unwrap();
    assert!(!app.poll_session_picker_load());
    assert!(app.session_picker_overlay.is_none());
    sender
        .send(SessionListUpdate::Fresh(Ok((vec![], vec![]))))
        .unwrap();
    assert!(!app.poll_session_picker_load());
    assert!(app.session_picker_overlay.is_none());
    assert!(app.pending_session_picker_load.is_none());
}

#[test]
fn slash_command_submit_retains_pending_images() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    let _guard = runtime.enter();
    let mut app = create_test_app();

    app.pending_images
        .push(("image/png".to_string(), "aGVsbG8=".to_string()));
    app.input = "/help".to_string();
    app.submit_input();

    // Slash commands are handled locally and must not consume attached images;
    // the images stay pending and go out with the next real prompt submission.
    assert_eq!(app.pending_images.len(), 1);
    assert_eq!(app.pending_images[0].0, "image/png");
    assert!(app.input.is_empty());
}

#[test]
fn slash_sessions_alias_opens_session_picker_overlay_locally() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    let _guard = runtime.enter();
    let mut app = create_test_app();

    app.input = "/sessions".to_string();
    app.submit_input();

    assert!(app.session_picker_overlay.is_some());
    assert_eq!(app.session_picker_mode, SessionPickerMode::Resume);
    assert!(app.pending_session_picker_load.is_some());
    assert!(app.input.is_empty());
}

#[test]
fn slash_session_alias_opens_session_picker_overlay_locally() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    let _guard = runtime.enter();
    let mut app = create_test_app();

    app.input = "/session".to_string();
    app.submit_input();

    assert!(app.session_picker_overlay.is_some());
    assert_eq!(app.session_picker_mode, SessionPickerMode::Resume);
    assert!(app.pending_session_picker_load.is_some());
    assert!(app.input.is_empty());
}

#[test]
fn slash_active_opens_active_sessions_picker_locally() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    let _guard = runtime.enter();
    let mut app = create_test_app();

    app.input = "/active".to_string();
    app.submit_input();

    assert!(app.session_picker_overlay.is_some());
    assert_eq!(app.session_picker_mode, SessionPickerMode::ActiveSessions);
    assert!(app.pending_session_picker_load.is_some());
    assert!(app.input.is_empty());
}

#[test]
fn left_arrow_on_empty_input_is_a_noop_unless_opted_in() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    let _guard = runtime.enter();
    let mut app = create_test_app();

    // Default config: the active sessions manager gesture is opt-in, so Left
    // on an empty input must not open any overlay.
    assert!(!app.maybe_open_active_sessions_on_left());
    assert!(app.session_picker_overlay.is_none());

    // With text in the input the gesture never fires regardless of config.
    app.input = "hello".to_string();
    app.cursor_pos = 0;
    assert!(!app.maybe_open_active_sessions_on_left());
    assert!(app.session_picker_overlay.is_none());
}

#[test]
fn test_resize_redraw_is_debounced() {
    let mut app = create_test_app();

    assert!(app.should_redraw_after_resize());
    assert!(!app.should_redraw_after_resize());
    assert!(app.resize_redraw_pending);

    app.last_resize_redraw = Some(Instant::now() - Duration::from_millis(40));
    assert!(app.flush_pending_resize_redraw());
    assert!(!app.resize_redraw_pending);
    assert!(!app.flush_pending_resize_redraw());
}

#[test]
fn session_picker_preview_wheel_uses_shared_scroll_momentum() {
    use crate::tui::session_picker::{PreviewMessage, SessionInfo, SessionSource};
    // Build a session whose preview overflows a small pane so it can scroll.
    let mut messages = Vec::new();
    for i in 0..40 {
        messages.push(PreviewMessage {
            role: "user".to_string(),
            content: format!("prompt line {i}"),
            tool_calls: Vec::new(),
            tool_data: None,
            duration_secs: None,
            title: None,
            timestamp: None,
        });
        messages.push(PreviewMessage {
            role: "assistant".to_string(),
            content: format!("assistant reply {i}"),
            tool_calls: Vec::new(),
            tool_data: None,
            duration_secs: None,
            title: None,
            timestamp: None,
        });
    }
    let session = SessionInfo {
        id: "session_scroll".to_string(),
        parent_id: None,
        short_name: "scroll".to_string(),
        icon: "s".to_string(),
        title: "Scroll".to_string(),
        message_count: messages.len(),
        user_message_count: 40,
        assistant_message_count: 40,
        created_at: chrono::Utc::now(),
        last_message_time: chrono::Utc::now(),
        last_active_at: None,
        working_dir: None,
        model: None,
        provider_key: None,
        is_canary: false,
        is_debug: false,
        saved: false,
        save_label: None,
        status: crate::session::SessionStatus::Closed,
        needs_catchup: false,
        estimated_tokens: 0,
        first_user_prompt: Some("prompt line 0".to_string()),
        messages_preview: messages,
        search_index: "scroll".to_string(),
        server_name: None,
        server_icon: None,
        source: SessionSource::Jcode,
        resume_target: crate::tui::session_picker::ResumeTarget::JcodeSession {
            session_id: "session_scroll".to_string(),
        },
        external_path: None,
        user_intention: None,
        todo_statuses: Vec::new(),
    };

    let mut picker = crate::tui::session_picker::SessionPicker::new(vec![session]);
    // Render once so the preview pane area + max scroll are populated, and the
    // auto-scroll-to-bottom completes (so a wheel up has room to move). Wheel
    // routing is coordinate-based, so pane focus does not matter here.
    let backend = ratatui::backend::TestBackend::new(120, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("render picker");

    let mut app = create_test_app();
    app.session_picker_mode = SessionPickerMode::Resume;
    app.session_picker_overlay = Some(RefCell::new(picker));

    let scroll_before = app
        .session_picker_overlay
        .as_ref()
        .unwrap()
        .borrow()
        .preview_scroll_offset_for_test();
    assert!(
        scroll_before > 0,
        "long preview should auto-scroll to the bottom on first render"
    );

    // A wheel up over the preview pane (left ~60% of width) routes through the
    // shared mouse-scroll momentum (enqueue + drain) instead of an instant jump,
    // and actually moves the preview offset.
    let scroll_only = app.handle_mouse_event(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::ScrollUp,
        column: 20,
        row: 10,
        modifiers: crossterm::event::KeyModifiers::empty(),
    });
    assert!(
        scroll_only,
        "preview wheel should be classified as scroll-only"
    );
    // Drain any remaining queued momentum so the move completes.
    for _ in 0..32 {
        app.progress_mouse_scroll_animation();
    }
    let scroll_after = app
        .session_picker_overlay
        .as_ref()
        .unwrap()
        .borrow()
        .preview_scroll_offset_for_test();
    assert!(
        scroll_after < scroll_before,
        "wheel up should scroll the preview toward the top (before={scroll_before}, after={scroll_after})"
    );
    assert!(
        !app.has_pending_mouse_scroll_animation(),
        "momentum queue should drain to empty"
    );
}

include!("release_commands.rs");

#[test]
fn test_compact_mode_command_updates_local_session_mode() {
    let mut app = create_test_app();

    app.input = "/compact mode semantic".to_string();
    app.submit_input();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let mode = rt.block_on(async { app.registry.compaction().read().await.mode() });
    assert_eq!(mode, crate::config::CompactionMode::Semantic);

    let last = app.display_messages().last().expect("missing response");
    assert_eq!(last.role, "system");
    assert_eq!(last.content, "✓ Compaction mode → semantic");
}

#[path = "part_01_runtime_mode_status.rs"]
mod runtime_mode_status;

#[path = "part_01/command_dispatch.rs"]
mod command_dispatch;
#[path = "part_01/command_help.rs"]
mod command_help;
#[path = "part_01/panel_commands.rs"]
mod panel_commands;
#[path = "part_01/session_catchup.rs"]
mod session_catchup;
