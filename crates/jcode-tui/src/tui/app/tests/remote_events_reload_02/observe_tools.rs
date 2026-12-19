// Purpose: Trace tool execution and completion through remote events and terminal redraws.
// Invariants: Flush preceding assistant text and redraw severity indicators without leaving stale cells.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/observe_tools.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_handle_server_event_tool_start_flushes_streaming_text_before_tool_message() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.streaming.streaming_text = "Let me inspect those files first.".to_string();

    app.handle_server_event(
        crate::protocol::ServerEvent::ToolStart {
            id: "tool_batch".to_string(),
            name: "batch".to_string(),
        },
        &mut remote,
    );

    assert!(app.streaming.streaming_text.is_empty());
    assert_eq!(app.display_messages().len(), 1);
    assert_eq!(app.display_messages()[0].role, "assistant");
    assert_eq!(
        app.display_messages()[0].content,
        "Let me inspect those files first."
    );
    assert_eq!(app.streaming_tool_calls.len(), 1);
    assert_eq!(app.streaming_tool_calls[0].name, "batch");
    assert!(matches!(app.status, ProcessingStatus::RunningTool(ref name) if name == "batch"));
}

#[test]
fn test_handle_server_event_remote_observe_tracks_tool_exec_and_done() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.input = "/observe on".to_string();
    app.submit_input();
    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("observe"));

    app.handle_server_event(
        crate::protocol::ServerEvent::ToolStart {
            id: "tool_read".to_string(),
            name: "read".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolInput {
            id: None,
            delta: r#"{"file_path":"src/main.rs","start_line":1,"end_line":10}"#.to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolExec {
            id: "tool_read".to_string(),
            name: "read".to_string(),
        },
        &mut remote,
    );

    let page = app.side_panel.focused_page().expect("missing observe page");
    assert!(
        page.content
            .contains("Latest tool call emitted by the model")
    );
    assert!(page.content.contains("read"));
    assert!(page.content.contains("src/main.rs"));

    app.handle_server_event(
        crate::protocol::ServerEvent::ToolDone {
            id: "tool_read".to_string(),
            name: "read".to_string(),
            output: "1 fn main() {}".to_string(),
            error: None,
        },
        &mut remote,
    );

    let page = app.side_panel.focused_page().expect("missing observe page");
    let token_label =
        crate::util::format_approx_token_count(crate::util::estimate_tokens("1 fn main() {}"));
    assert!(page.content.contains("Latest tool result added to context"));
    assert!(page.content.contains("Status: completed"));
    assert!(page.content.contains("Returned to context"));
    assert!(page.content.contains(&token_label));
    assert!(page.content.contains("1 fn main() {}"));
}

#[test]
fn test_handle_remote_event_redraws_observe_tool_exec_immediately() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let backend = ratatui::backend::TestBackend::new(90, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let mut state = super::super::remote::RemoteRunState::default();

    app.input = "/observe on".to_string();
    app.submit_input();

    let (outcome, needs_redraw) = rt
        .block_on(super::super::remote::handle_remote_event(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            crate::tui::backend::RemoteRead::Event(crate::protocol::ServerEvent::ToolStart {
                id: "tool_read".to_string(),
                name: "read".to_string(),
            }),
        ))
        .expect("tool start should succeed");
    if needs_redraw {
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
    }
    assert!(matches!(
        outcome,
        super::super::remote::RemoteEventOutcome::Continue
    ));

    let (outcome, needs_redraw) = rt
        .block_on(super::super::remote::handle_remote_event(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            crate::tui::backend::RemoteRead::Event(crate::protocol::ServerEvent::ToolInput {
                id: None,
                delta: r#"{"file_path":"src/main.rs","start_line":1,"end_line":10}"#.to_string(),
            }),
        ))
        .expect("tool input should succeed");
    if needs_redraw {
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
    }
    assert!(matches!(
        outcome,
        super::super::remote::RemoteEventOutcome::Continue
    ));

    let (outcome, needs_redraw) = rt
        .block_on(super::super::remote::handle_remote_event(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            crate::tui::backend::RemoteRead::Event(crate::protocol::ServerEvent::ToolExec {
                id: "tool_read".to_string(),
                name: "read".to_string(),
            }),
        ))
        .expect("tool exec should succeed");
    assert!(needs_redraw, "observe tool exec should request redraw");
    if needs_redraw {
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
    }
    assert!(matches!(
        outcome,
        super::super::remote::RemoteEventOutcome::Continue
    ));

    let text = buffer_to_text(&terminal);
    assert!(
        text.contains("Latest tool call emitted by the"),
        "observe tool exec should redraw immediately:\n{text}"
    );
    assert!(text.contains("Tool input"));
    assert!(text.contains("src/main.rs"));
}

#[test]
fn test_handle_remote_event_redraws_observe_tool_done_immediately() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let backend = ratatui::backend::TestBackend::new(90, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let mut state = super::super::remote::RemoteRunState::default();

    app.input = "/observe on".to_string();
    app.submit_input();

    let (_, needs_redraw) = rt
        .block_on(super::super::remote::handle_remote_event(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            crate::tui::backend::RemoteRead::Event(crate::protocol::ServerEvent::ToolStart {
                id: "tool_read".to_string(),
                name: "read".to_string(),
            }),
        ))
        .expect("tool start should succeed");
    if needs_redraw {
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
    }
    let (_, needs_redraw) = rt
        .block_on(super::super::remote::handle_remote_event(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            crate::tui::backend::RemoteRead::Event(crate::protocol::ServerEvent::ToolInput {
                id: None,
                delta: r#"{"file_path":"src/main.rs","start_line":1,"end_line":10}"#.to_string(),
            }),
        ))
        .expect("tool input should succeed");
    if needs_redraw {
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
    }
    let (_, needs_redraw) = rt
        .block_on(super::super::remote::handle_remote_event(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            crate::tui::backend::RemoteRead::Event(crate::protocol::ServerEvent::ToolExec {
                id: "tool_read".to_string(),
                name: "read".to_string(),
            }),
        ))
        .expect("tool exec should succeed");
    if needs_redraw {
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
    }

    let (outcome, needs_redraw) = rt
        .block_on(super::super::remote::handle_remote_event(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            crate::tui::backend::RemoteRead::Event(crate::protocol::ServerEvent::ToolDone {
                id: "tool_read".to_string(),
                name: "read".to_string(),
                output: "1 fn main() {}".to_string(),
                error: None,
            }),
        ))
        .expect("tool done should succeed");
    assert!(needs_redraw, "observe tool done should request redraw");
    if needs_redraw {
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &app))
            .unwrap();
    }
    assert!(matches!(
        outcome,
        super::super::remote::RemoteEventOutcome::Continue
    ));

    let text = buffer_to_text(&terminal);
    assert!(
        text.contains("Latest tool result added to"),
        "observe tool done should redraw immediately:\n{text}"
    );
    assert!(text.contains("Status: completed"));
    assert!(text.contains("Returned to context:"));
}

#[test]
fn test_observe_marks_large_tool_results() {
    let mut app = create_test_app();
    app.input = "/observe on".to_string();
    app.submit_input();

    let tool_call = crate::message::ToolCall {
        id: "tool_big".to_string(),
        name: "read".to_string(),
        input: serde_json::json!({"file_path": "large.txt"}),
        intent: None,
        thought_signature: None,
    };
    let output = "x".repeat(48_000);
    app.observe_tool_result(&tool_call, &output, false, Some("read"));

    let page = app.side_panel.focused_page().expect("missing observe page");
    assert!(page.content.contains("12k tok"));
    assert!(page.content.contains("[very large]"));
    assert!(!page.content.contains('🔴'));
    assert!(!page.content.contains('⚠'));
}

#[test]
fn test_observe_repaint_does_not_leave_severity_badge_artifact() {
    let _lock = scroll_render_test_lock();

    let mut app = create_test_app();
    app.input = "/observe on".to_string();
    app.submit_input();

    let backend = ratatui::backend::TestBackend::new(90, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");

    let tool_call = crate::message::ToolCall {
        id: "tool_big".to_string(),
        name: "read".to_string(),
        input: serde_json::json!({"file_path": "large.txt"}),
        intent: None,
        thought_signature: None,
    };

    let large_output = "x".repeat(48_000);
    app.observe_tool_result(&tool_call, &large_output, false, Some("read"));
    let first = render_and_snap(&app, &mut terminal);
    assert!(first.contains("[very large]"));

    app.observe_tool_result(&tool_call, "ok", false, Some("read"));
    let second = render_and_snap(&app, &mut terminal);

    assert!(!second.contains("[very large]"));
    assert!(!second.contains('🔴'));
    assert!(!second.contains('⚠'));
}
