// Purpose: Check slow frame history, input line counting and repeated draws of overlays and headers, and hold prepared frame fixtures the other fragments use.
// Invariants: Drawing the same state twice gives the same buffer; tests that draw hold the render lock.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/inline_picker/schema.rs
// ├── crates/jcode-tui/src/tui/ui/copy_snapshots.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui/display_width.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/flicker.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_status.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/deep_idle_redraw.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/flicker_history.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/notification_row.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// └── external: ratatui [test]
fn record_test_chat_snapshot(text: &str) {
    clear_copy_viewport_snapshot();
    let width = line_display_width(text);
    record_copy_viewport_snapshot(
        Arc::new(vec![text.to_string()]),
        Arc::new(vec![0]),
        Arc::new(vec![text.to_string()]),
        Arc::new(vec![WrappedLineMap {
            raw_line: 0,
            start_col: 0,
            end_col: width,
        }]),
        0,
        1,
        Rect::new(0, 0, 80, 5),
        &[0],
    );
}

fn make_prepared_messages_with_content_bytes(bytes: usize, marker: &str) -> Arc<PreparedMessages> {
    let content = format!(
        "{}{}",
        marker,
        "x".repeat(bytes.saturating_sub(marker.len()))
    );
    Arc::new(PreparedMessages {
        wrapped_lines: vec![Line::from(content.clone())],
        wrapped_plain_lines: Arc::new(vec![content.clone()]),
        wrapped_copy_offsets: Arc::new(vec![0]),
        raw_plain_lines: Arc::new(vec![content]),
        wrapped_line_map: Arc::new(Vec::new()),
        wrapped_user_indices: Vec::new(),
        wrapped_user_prompt_starts: Vec::new(),
        wrapped_user_prompt_ends: Vec::new(),
        user_prompt_texts: Vec::new(),
        image_regions: Vec::new(),
        edit_tool_ranges: Vec::new(),
        copy_targets: Vec::new(),
        message_boundaries: Vec::new(),
        mermaid_pending_epoch: None,
    })
}

fn make_oversized_prepared_messages(marker: &str) -> Arc<PreparedMessages> {
    make_prepared_messages_with_content_bytes(12 * 1024 * 1024, marker)
}

fn make_prepared_chat_frame(prepared: Arc<PreparedMessages>) -> Arc<PreparedChatFrame> {
    Arc::new(PreparedChatFrame::from_single(prepared))
}

fn make_prepared_chat_frame_with_content_bytes(
    bytes: usize,
    marker: &str,
) -> Arc<PreparedChatFrame> {
    make_prepared_chat_frame(make_prepared_messages_with_content_bytes(bytes, marker))
}

fn make_oversized_prepared_chat_frame(marker: &str) -> Arc<PreparedChatFrame> {
    make_prepared_chat_frame(make_oversized_prepared_messages(marker))
}

#[test]
fn test_calculate_input_lines_empty() {
    assert_eq!(calculate_input_lines("", 80), 1);
}

#[test]
fn test_inline_ui_gap_height_only_when_inline_ui_visible() {
    let state = TestState::default();
    assert_eq!(inline_ui_gap_height(&state), 0);

    let inline_interactive_state = crate::tui::InlineInteractiveState {
        kind: crate::tui::PickerKind::Model,
        entries: vec![],
        filtered: vec![],
        selected: 0,
        column: 0,
        filter: String::new(),
        preview: false,
        scoped_route_restore: Vec::new(),
        effort_step: None,
    };
    let state_with_picker = TestState {
        inline_interactive_state: Some(inline_interactive_state),
        ..Default::default()
    };
    assert_eq!(inline_ui_gap_height(&state_with_picker), 1);

    let state_with_inline_view = TestState {
        inline_view_state: Some(crate::tui::InlineViewState {
            title: "USAGE".to_string(),
            status: Some("refreshing".to_string()),
            lines: vec!["Refreshing usage".to_string()],
        }),
        ..Default::default()
    };
    assert_eq!(inline_ui_gap_height(&state_with_inline_view), 1);
}

#[test]
fn test_slow_frame_history_retains_recent_samples() {
    let _lock = viewport_snapshot_test_lock();
    clear_slow_frame_history_for_tests();
    record_slow_frame_sample(SlowFrameSample {
        timestamp_ms: 1,
        threshold_ms: 40.0,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        status: "Idle".to_string(),
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: false,
        auto_scroll_paused: false,
        display_messages: 10,
        display_messages_version: 3,
        user_messages: 5,
        queued_messages: 0,
        streaming_text_len: 0,
        prepare_ms: 12.0,
        draw_ms: 9.0,
        total_ms: 41.0,
        messages_ms: Some(7.0),
        input_event: None,
        scroll_delta: None,
        model_picker_open: false,
        resources: Default::default(),
        perf: FramePerfStats {
            viewport_total_wrapped_lines: 200,
            body_misses: 1,
            ..Default::default()
        },
    });
    record_slow_frame_sample(SlowFrameSample {
        timestamp_ms: 2,
        threshold_ms: 40.0,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        status: "Streaming".to_string(),
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: true,
        auto_scroll_paused: true,
        display_messages: 11,
        display_messages_version: 4,
        user_messages: 5,
        queued_messages: 1,
        streaming_text_len: 120,
        prepare_ms: 20.0,
        draw_ms: 15.0,
        total_ms: 55.0,
        messages_ms: Some(14.0),
        input_event: None,
        scroll_delta: None,
        model_picker_open: false,
        resources: Default::default(),
        perf: FramePerfStats {
            viewport_total_wrapped_lines: 240,
            body_hits: 1,
            ..Default::default()
        },
    });

    let payload = debug_slow_frame_history(8);
    assert_eq!(payload["buffered_samples"], 2);
    assert_eq!(payload["returned_samples"], 2);
    assert_eq!(payload["summary"]["max_total_ms"], 55.0);
    assert_eq!(payload["samples"][1]["status"], "Streaming");
    assert_eq!(payload["samples"][0]["perf"]["body_misses"], 1);
}

fn buffer_to_text(terminal: &ratatui::Terminal<ratatui::backend::TestBackend>) -> String {
    let buf = terminal.backend().buffer();
    let width = buf.area.width as usize;
    let height = buf.area.height as usize;
    let mut lines = Vec::with_capacity(height);
    for y in 0..height {
        let mut line = String::with_capacity(width);
        for x in 0..width {
            line.push_str(buf[(x as u16, y as u16)].symbol());
        }
        lines.push(line.trim_end().to_string());
    }
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

#[test]
fn test_changelog_overlay_repeated_renders_are_stable() {
    let _lock = viewport_snapshot_test_lock();
    let state = TestState {
        changelog_scroll: Some(0),
        chat_native_scrollbar: true,
        ..Default::default()
    };
    let sizes = [
        (24_u16, 10_u16),
        (28, 12),
        (32, 14),
        (36, 16),
        (40, 18),
        (48, 20),
        (60, 20),
        (72, 24),
    ];

    for (width, height) in sizes {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
        let mut frames = Vec::new();
        clear_flicker_frame_history_for_tests();
        for _ in 0..3 {
            terminal
                .draw(|frame| crate::tui::ui::draw(frame, &state))
                .expect("overlay draw should succeed");
            frames.push(buffer_to_text(&terminal));
        }
        assert!(
            frames.windows(2).all(|pair| pair[0] == pair[1]),
            "expected stable changelog overlay renders at {width}x{height}, got differing frames: {frames:#?}"
        );

        let payload = debug_flicker_frame_history(8);
        assert_eq!(
            payload["buffered_samples"], 3,
            "expected overlay frames to be recorded for flicker diagnostics at {width}x{height}"
        );
    }
}

#[test]
fn test_updates_header_repeated_renders_stay_stable_near_scrollbar_threshold() {
    let _lock = viewport_snapshot_test_lock();
    let _fixture = super::header::scoped_unseen_changelog_entries_override_for_tests(vec![
        "Update one".to_string(),
        "Update two".to_string(),
        "Update three".to_string(),
        "Update four".to_string(),
        "Update five".to_string(),
    ]);

    let state = TestState {
        display_messages: vec![DisplayMessage::assistant("ok")],
        messages_version: 1,
        chat_native_scrollbar: true,
        ..Default::default()
    };

    let mut unstable = Vec::new();
    for width in 22_u16..=28 {
        for height in 10_u16..=18 {
            let backend = ratatui::backend::TestBackend::new(width, height);
            let mut terminal =
                ratatui::Terminal::new(backend).expect("failed to create test terminal");
            let mut frames = Vec::new();
            clear_flicker_frame_history_for_tests();
            for _ in 0..4 {
                terminal
                    .draw(|frame| crate::tui::ui::draw(frame, &state))
                    .expect("header draw should succeed");
                frames.push(buffer_to_text(&terminal));
            }
            if frames.windows(2).any(|pair| pair[0] != pair[1]) {
                unstable.push((width, height, frames));
            }
        }
    }

    assert!(
        unstable.is_empty(),
        "expected updates header to render stably near scrollbar threshold, found unstable sizes: {unstable:#?}"
    );
}

include!("frame_flicker/flicker_history.rs");
include!("frame_flicker/notification_row.rs");
include!("frame_flicker/deep_idle_redraw.rs");
