// Purpose: Check which frame sequences count as flicker and which are normal streaming, batch progress or scrolling.
// Invariants: Visible content changes are never reported as flicker, and each test clears the shared history.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/flicker_history.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/flicker.rs
// └── crates/jcode-tui/src/tui/ui_tests/mod.rs
fn test_flicker_sample(timestamp_ms: u64, visible_hash: u64) -> FlickerFrameSample {
    FlickerFrameSample {
        timestamp_ms,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        display_messages_version: 9,
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: false,
        auto_scroll_paused: false,
        scroll: 100,
        visible_end: 120,
        visible_lines: 20,
        total_wrapped_lines: 1000,
        prompt_preview_lines: 0,
        messages_area_width: 90,
        messages_area_height: 24,
        content_width: 89,
        chat_scrollbar_visible: true,
        visible_hash,
        visible_streaming_hash: 0,
        visible_batch_progress_hash: 0,
        total_ms: 5.0,
        prepare_ms: 2.0,
        draw_ms: 1.5,
    }
}

#[test]
fn test_flicker_frame_history_detects_same_state_hash_change() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    record_flicker_frame_sample(FlickerFrameSample {
        timestamp_ms: 10,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        display_messages_version: 9,
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: false,
        auto_scroll_paused: false,
        scroll: 100,
        visible_end: 120,
        visible_lines: 20,
        total_wrapped_lines: 1000,
        prompt_preview_lines: 0,
        messages_area_width: 90,
        messages_area_height: 24,
        content_width: 89,
        chat_scrollbar_visible: true,
        visible_hash: 111,
        visible_streaming_hash: 0,
        visible_batch_progress_hash: 0,
        total_ms: 5.0,
        prepare_ms: 2.0,
        draw_ms: 1.5,
    });
    record_flicker_frame_sample(FlickerFrameSample {
        timestamp_ms: 11,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        display_messages_version: 9,
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: false,
        auto_scroll_paused: false,
        scroll: 100,
        visible_end: 120,
        visible_lines: 20,
        total_wrapped_lines: 1000,
        prompt_preview_lines: 0,
        messages_area_width: 90,
        messages_area_height: 24,
        content_width: 89,
        chat_scrollbar_visible: true,
        visible_hash: 222,
        visible_streaming_hash: 0,
        visible_batch_progress_hash: 0,
        total_ms: 5.5,
        prepare_ms: 2.2,
        draw_ms: 1.6,
    });

    let payload = debug_flicker_frame_history(8);
    assert_eq!(payload["buffered_samples"], 2);
    assert_eq!(payload["buffered_events"], 1);
    assert_eq!(payload["summary"]["visible_hash_change_events"], 1);
    assert_eq!(
        payload["events"][0]["kind"],
        "visible_hash_changed_same_state"
    );
}

#[test]
fn test_flicker_frame_history_detects_layout_oscillation() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    for (timestamp_ms, content_width, visible_hash) in
        [(20, 89, 333_u64), (21, 88, 444), (22, 89, 333)]
    {
        record_flicker_frame_sample(FlickerFrameSample {
            timestamp_ms,
            session_id: Some("session_test".to_string()),
            session_name: Some("test".to_string()),
            display_messages_version: 10,
            diff_mode: "Off".to_string(),
            centered: false,
            is_processing: false,
            auto_scroll_paused: false,
            scroll: 250,
            visible_end: 270,
            visible_lines: 20,
            total_wrapped_lines: 1200,
            prompt_preview_lines: 0,
            messages_area_width: 90,
            messages_area_height: 24,
            content_width,
            chat_scrollbar_visible: true,
            visible_hash,
            visible_streaming_hash: 0,
            visible_batch_progress_hash: 0,
            total_ms: 6.0,
            prepare_ms: 2.0,
            draw_ms: 1.0,
        });
    }

    let payload = debug_flicker_frame_history(8);
    assert_eq!(payload["buffered_samples"], 3);
    assert_eq!(payload["summary"]["layout_oscillation_events"], 1);
    let events = payload["events"]
        .as_array()
        .expect("events should be an array");
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "layout_oscillation"),
        "expected at least one layout_oscillation event"
    );
}

#[test]
fn test_flicker_frame_history_detects_layout_feedback_oscillation() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    for sample in [
        FlickerFrameSample {
            timestamp_ms: 30,
            session_id: Some("session_test".to_string()),
            session_name: Some("test".to_string()),
            display_messages_version: 11,
            diff_mode: "Off".to_string(),
            centered: false,
            is_processing: false,
            auto_scroll_paused: false,
            scroll: 0,
            visible_end: 10,
            visible_lines: 10,
            total_wrapped_lines: 10,
            prompt_preview_lines: 0,
            messages_area_width: 22,
            messages_area_height: 12,
            content_width: 21,
            chat_scrollbar_visible: false,
            visible_hash: 111,
            visible_streaming_hash: 0,
            visible_batch_progress_hash: 0,
            total_ms: 4.0,
            prepare_ms: 1.0,
            draw_ms: 1.0,
        },
        FlickerFrameSample {
            timestamp_ms: 31,
            session_id: Some("session_test".to_string()),
            session_name: Some("test".to_string()),
            display_messages_version: 11,
            diff_mode: "Off".to_string(),
            centered: false,
            is_processing: false,
            auto_scroll_paused: false,
            scroll: 7,
            visible_end: 17,
            visible_lines: 10,
            total_wrapped_lines: 17,
            prompt_preview_lines: 1,
            messages_area_width: 22,
            messages_area_height: 12,
            content_width: 20,
            chat_scrollbar_visible: true,
            visible_hash: 222,
            visible_streaming_hash: 0,
            visible_batch_progress_hash: 0,
            total_ms: 4.2,
            prepare_ms: 1.1,
            draw_ms: 1.0,
        },
        FlickerFrameSample {
            timestamp_ms: 32,
            session_id: Some("session_test".to_string()),
            session_name: Some("test".to_string()),
            display_messages_version: 11,
            diff_mode: "Off".to_string(),
            centered: false,
            is_processing: false,
            auto_scroll_paused: false,
            scroll: 0,
            visible_end: 10,
            visible_lines: 10,
            total_wrapped_lines: 10,
            prompt_preview_lines: 0,
            messages_area_width: 22,
            messages_area_height: 12,
            content_width: 21,
            chat_scrollbar_visible: false,
            visible_hash: 111,
            visible_streaming_hash: 0,
            visible_batch_progress_hash: 0,
            total_ms: 4.1,
            prepare_ms: 1.0,
            draw_ms: 1.0,
        },
    ] {
        record_flicker_frame_sample(sample);
    }

    let payload = debug_flicker_frame_history(8);
    assert_eq!(payload["buffered_samples"], 3);
    assert_eq!(payload["summary"]["layout_feedback_oscillation_events"], 1);
    let events = payload["events"]
        .as_array()
        .expect("events should be an array");
    assert!(
        events
            .iter()
            .any(|event| event["kind"] == "layout_feedback_oscillation"),
        "expected at least one layout_feedback_oscillation event"
    );
}

#[test]
fn test_flicker_frame_history_ignores_visible_batch_progress_updates() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    record_flicker_frame_sample(FlickerFrameSample {
        timestamp_ms: 40,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        display_messages_version: 12,
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: true,
        auto_scroll_paused: false,
        scroll: 100,
        visible_end: 120,
        visible_lines: 20,
        total_wrapped_lines: 1000,
        prompt_preview_lines: 0,
        messages_area_width: 90,
        messages_area_height: 24,
        content_width: 89,
        chat_scrollbar_visible: true,
        visible_hash: 111,
        visible_streaming_hash: 0,
        visible_batch_progress_hash: 1,
        total_ms: 5.0,
        prepare_ms: 2.0,
        draw_ms: 1.5,
    });
    record_flicker_frame_sample(FlickerFrameSample {
        timestamp_ms: 41,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        display_messages_version: 12,
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: true,
        auto_scroll_paused: false,
        scroll: 100,
        visible_end: 120,
        visible_lines: 20,
        total_wrapped_lines: 1000,
        prompt_preview_lines: 0,
        messages_area_width: 90,
        messages_area_height: 24,
        content_width: 89,
        chat_scrollbar_visible: true,
        visible_hash: 222,
        visible_streaming_hash: 0,
        visible_batch_progress_hash: 2,
        total_ms: 5.1,
        prepare_ms: 2.0,
        draw_ms: 1.5,
    });

    let payload = debug_flicker_frame_history(8);
    assert_eq!(payload["buffered_samples"], 2);
    assert_eq!(payload["buffered_events"], 0);
}

#[test]
fn test_flicker_frame_history_ignores_visible_streaming_updates() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    record_flicker_frame_sample(FlickerFrameSample {
        timestamp_ms: 50,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        display_messages_version: 13,
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: true,
        auto_scroll_paused: false,
        scroll: 100,
        visible_end: 120,
        visible_lines: 20,
        total_wrapped_lines: 1000,
        prompt_preview_lines: 0,
        messages_area_width: 90,
        messages_area_height: 24,
        content_width: 89,
        chat_scrollbar_visible: true,
        visible_hash: 111,
        visible_streaming_hash: 1,
        visible_batch_progress_hash: 0,
        total_ms: 5.0,
        prepare_ms: 2.0,
        draw_ms: 1.5,
    });
    record_flicker_frame_sample(FlickerFrameSample {
        timestamp_ms: 51,
        session_id: Some("session_test".to_string()),
        session_name: Some("test".to_string()),
        display_messages_version: 13,
        diff_mode: "Off".to_string(),
        centered: false,
        is_processing: true,
        auto_scroll_paused: false,
        scroll: 100,
        visible_end: 120,
        visible_lines: 20,
        total_wrapped_lines: 1000,
        prompt_preview_lines: 0,
        messages_area_width: 90,
        messages_area_height: 24,
        content_width: 89,
        chat_scrollbar_visible: true,
        visible_hash: 222,
        visible_streaming_hash: 2,
        visible_batch_progress_hash: 0,
        total_ms: 5.1,
        prepare_ms: 2.0,
        draw_ms: 1.5,
    });

    let payload = debug_flicker_frame_history(8);
    assert_eq!(payload["buffered_samples"], 2);
    assert_eq!(payload["buffered_events"], 0);
}

#[test]
fn test_flicker_frame_history_ignores_live_batch_hash_noise() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    let mut first = test_flicker_sample(60, 111);
    first.is_processing = true;
    first.visible_batch_progress_hash = 77;
    let mut second = test_flicker_sample(61, 222);
    second.is_processing = true;
    second.visible_batch_progress_hash = 77;

    record_flicker_frame_sample(first);
    record_flicker_frame_sample(second);

    let payload = debug_flicker_frame_history(8);
    assert_eq!(payload["buffered_samples"], 2);
    assert_eq!(payload["buffered_events"], 0);
}

#[test]
fn test_flicker_frame_history_ignores_manual_scroll_feedback() {
    let _lock = viewport_snapshot_test_lock();
    clear_flicker_frame_history_for_tests();
    for (timestamp_ms, scroll, visible_hash) in [(70, 100, 111), (71, 101, 222), (72, 100, 111)] {
        let mut sample = test_flicker_sample(timestamp_ms, visible_hash);
        sample.auto_scroll_paused = true;
        sample.scroll = scroll;
        sample.visible_end = scroll + sample.visible_lines;
        record_flicker_frame_sample(sample);
    }

    let payload = debug_flicker_frame_history(8);
    assert_eq!(payload["buffered_samples"], 3);
    assert_eq!(payload["buffered_events"], 0);
}
