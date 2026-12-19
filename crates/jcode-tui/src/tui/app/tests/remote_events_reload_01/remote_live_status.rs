// Purpose: Check side pane images, generated images, MCP updates and reasoning deltas.
// Invariants: Ignore inactive sessions, keep generated images inline and preserve a running tool status.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/remote_live_status.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_handle_server_event_side_pane_images_populates_pane_live() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.side_panel = crate::side_panel::SidePanelSnapshot::default();
    app.remote_session_id = Some("session_active".to_string());
    assert!(app.remote_side_pane_images.is_empty());

    let needs_redraw = app.handle_server_event(
        crate::protocol::ServerEvent::SidePaneImages {
            session_id: "session_active".to_string(),
            images: vec![crate::session::RenderedImage {
                history_message_index: None,
                media_type: "image/png".to_string(),
                data: "image-data".to_string(),
                label: Some("openclaw.png".to_string()),
                source: crate::session::RenderedImageSource::ToolResult {
                    tool_name: "read".to_string(),
                },
                anchor: None,
            }],
        },
        &mut remote,
    );

    assert!(needs_redraw, "live side-pane image should request a redraw");
    assert_eq!(app.remote_side_pane_images.len(), 1);
    // Images render inline in the transcript now, so a live image must not flip
    // the side panel or arm the old auto-hide timer.
    assert!(!app.side_panel_user_hidden);
    assert!(<App as crate::tui::TuiState>::pin_images(&app));
    assert!(app.pinned_images_auto_hide_deadline.is_none());
}

#[test]
fn test_native_generated_image_renders_inline_without_opening_side_panel() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.side_panel = crate::side_panel::SidePanelSnapshot::default();
    app.remote_session_id = Some("session_active".to_string());

    let generated_redraw = app.handle_server_event(
        crate::protocol::ServerEvent::GeneratedImage {
            id: "image_call_123".to_string(),
            path: "/tmp/generated.png".to_string(),
            metadata_path: Some("/tmp/generated.json".to_string()),
            output_format: "png".to_string(),
            revised_prompt: Some("a green square".to_string()),
        },
        &mut remote,
    );
    let image_redraw = app.handle_server_event(
        crate::protocol::ServerEvent::SidePaneImages {
            session_id: "session_active".to_string(),
            images: vec![crate::session::RenderedImage {
                history_message_index: None,
                media_type: "image/png".to_string(),
                data: "image-data".to_string(),
                label: Some("/tmp/generated.png".to_string()),
                source: crate::session::RenderedImageSource::ToolResult {
                    tool_name: crate::message::GENERATED_IMAGE_TOOL_NAME.to_string(),
                },
                anchor: Some(crate::session::RenderedImageAnchor::ToolCall {
                    id: "image_call_123".to_string(),
                }),
            }],
        },
        &mut remote,
    );

    assert!(generated_redraw);
    assert!(image_redraw);
    assert!(!app.side_panel.has_pages());
    assert_eq!(app.remote_side_pane_images.len(), 1);
    assert_eq!(
        app.remote_side_pane_images[0].anchor,
        Some(crate::session::RenderedImageAnchor::ToolCall {
            id: "image_call_123".to_string(),
        })
    );
    let generated_row = app
        .display_messages
        .iter()
        .find(|message| {
            message
                .tool_data
                .as_ref()
                .is_some_and(|tool| tool.id == "image_call_123")
        })
        .expect("generated image tool row");
    assert_eq!(generated_row.title.as_deref(), Some("Generated image"));
}

#[test]
fn test_handle_server_event_side_pane_images_ignores_inactive_session() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.remote_session_id = Some("session_active".to_string());

    let needs_redraw = app.handle_server_event(
        crate::protocol::ServerEvent::SidePaneImages {
            session_id: "session_other".to_string(),
            images: vec![crate::session::RenderedImage {
                history_message_index: None,
                media_type: "image/png".to_string(),
                data: "image-data".to_string(),
                label: None,
                source: crate::session::RenderedImageSource::ToolResult {
                    tool_name: "read".to_string(),
                },
                anchor: None,
            }],
        },
        &mut remote,
    );

    assert!(!needs_redraw);
    assert!(app.remote_side_pane_images.is_empty());
}

#[test]
fn test_handle_server_event_mcp_status_updates_tools_without_status_notice() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::McpStatus {
            servers: vec!["agentcard:8".to_string()],
        },
        &mut remote,
    );

    assert_eq!(app.mcp_server_names, vec![("agentcard".to_string(), 8)]);
    assert_eq!(app.status_notice(), None);
}

#[test]
fn test_handle_server_event_reasoning_delta_shows_thinking_status() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_processing = true;
    // Server emits ConnectionPhase::Streaming when reasoning starts (to kick the
    // TPS timer), so the status arrives as Streaming.
    app.status = ProcessingStatus::Streaming;

    app.handle_server_event(
        crate::protocol::ServerEvent::ReasoningDelta {
            text: "weighing options".to_string(),
        },
        &mut remote,
    );

    // Live reasoning should read as "thinking", not "streaming".
    assert!(matches!(app.status, ProcessingStatus::Thinking(_)));

    // Real output text flips the status back to streaming.
    app.handle_server_event(
        crate::protocol::ServerEvent::TextDelta {
            text: "Here is the answer".to_string(),
        },
        &mut remote,
    );
    assert!(matches!(app.status, ProcessingStatus::Streaming));
}

#[test]
fn test_handle_server_event_reasoning_delta_keeps_tool_status() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_processing = true;
    app.status = ProcessingStatus::RunningTool("bash".to_string());

    app.handle_server_event(
        crate::protocol::ServerEvent::ReasoningDelta {
            text: "post-tool reflection".to_string(),
        },
        &mut remote,
    );

    // A running tool must not be masked by reasoning text.
    assert!(matches!(app.status, ProcessingStatus::RunningTool(_)));
}
