// Purpose: Check the notification row for flicker warnings, usage reset hints, reset expiry and cache expiry notices.
// Invariants: A notice stays on one row, and estimated cache lifetimes never create an expiry notice.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/notification_row.rs
// ├── crates/jcode-base/src/usage/model/openai.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/flicker.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_area.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_spans.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: chrono [test]
// └── external: ratatui [test]
#[test]
fn test_reset_available_hint_renders_and_keeps_redrawing_at_deep_idle() {
    let _lock = viewport_snapshot_test_lock();
    let mut state = TestState {
        display_messages: vec![DisplayMessage::system("seed")],
        time_since_activity: Some(crate::tui::REDRAW_DEEP_IDLE_AFTER + Duration::from_secs(1)),
        openai_reset_hint: Some(
            "2 resets available · expiry unknown (2 resets) · /reset usage limits openai",
        ),
        ..Default::default()
    };
    assert!(crate::tui::TuiState::has_notification(&state));
    assert!(crate::tui::periodic_redraw_required(&state));
    assert_ne!(
        crate::tui::redraw_interval(&state),
        crate::tui::REDRAW_DEEP_IDLE
    );

    let mut terminal = Terminal::new(TestBackend::new(80, 3)).unwrap();
    terminal
        .draw(|frame| input_ui::draw_notification(frame, &state, Rect::new(0, 1, 80, 1)))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        })
        .collect();
    assert!(
        rows[1].contains(
            "2 resets available · expiry unknown (2 resets) · /reset usage limits openai"
        )
    );
    assert!(rows[0].trim().is_empty());
    assert!(rows[2].trim().is_empty());

    state.openai_reset_hint = None;
    assert!(!crate::tui::TuiState::has_notification(&state));
    assert!(!crate::tui::periodic_redraw_required(&state));
    assert_eq!(
        crate::tui::redraw_interval(&state),
        crate::tui::REDRAW_DEEP_IDLE
    );
}

#[test]
fn notification_spans_include_recent_flicker_warning_and_log_hint() {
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

    let state = TestState::default();
    let spans = input_ui::build_notification_spans(&state);
    let rendered = spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();

    assert!(
        rendered.contains("flicker detected"),
        "expected flicker warning in notification line, got: {rendered}"
    );
    assert!(
        rendered.contains("client:flicker-frames 32"),
        "expected flicker debug hint in notification line, got: {rendered}"
    );
    assert!(
        rendered.contains("logs:"),
        "expected log hint in notification line, got: {rendered}"
    );
    assert!(
        rendered.contains(&format!("[{}⇧Z]", if cfg!(target_os = "macos") { "⌥" } else { "Alt" })),
        "expected copy badge in notification line, got: {rendered}"
    );

    let target = recent_flicker_copy_target_for_key('z').expect("expected flicker copy target");
    assert_eq!(target.key, 'z');
    assert_eq!(target.copied_notice, "Copied flicker hint");
    assert!(target.content.contains("client:flicker-frames 32"));

    clear_flicker_frame_history_for_tests();
}

#[test]
fn test_cache_retention_estimates_never_create_proactive_expiry_ui() {
    let _lock = viewport_snapshot_test_lock();
    for ttl_secs in [300, 1800, 86400] {
        for remaining_secs in [ttl_secs, 180, 30, 0] {
            let info = crate::tui::CacheTtlInfo {
                is_estimate: true,
                remaining_secs,
                ttl_secs,
                is_cold: remaining_secs == 0,
                cold_for_secs: 90,
                cached_tokens: Some(4000),
            };
            assert!(!info.expiring_soon());
            assert!(!info.expiry_notification_active());
            let state = TestState {
                display_messages: vec![DisplayMessage::system("seed")],
                time_since_activity: Some(
                    crate::tui::REDRAW_DEEP_IDLE_AFTER + Duration::from_secs(1),
                ),
                cache_ttl_status: Some(info),
                ..Default::default()
            };
            let text = crate::tui::ui::input_ui::build_notification_spans(&state)
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>();
            assert!(
                !text.contains("cache"),
                "estimated TTL {ttl_secs}, remaining {remaining_secs}: {text}"
            );
            assert!(!crate::tui::TuiState::has_notification(&state));
            assert!(!crate::tui::periodic_redraw_required(&state));
            assert_eq!(
                crate::tui::redraw_interval(&state),
                crate::tui::REDRAW_DEEP_IDLE
            );
        }
    }
}

#[test]
fn test_cache_explicit_ttls_keep_expiry_notifications() {
    let _lock = viewport_snapshot_test_lock();
    for ttl_secs in [300, 3600] {
        for (remaining_secs, expected) in [(30, "cache 30s"), (0, "cache cold")] {
            let state = TestState {
                cache_ttl_status: Some(crate::tui::CacheTtlInfo {
                    is_estimate: false,
                    remaining_secs,
                    ttl_secs,
                    is_cold: remaining_secs == 0,
                    cold_for_secs: 10,
                    cached_tokens: Some(4000),
                }),
                ..Default::default()
            };
            assert!(crate::tui::TuiState::has_notification(&state));
            let text = crate::tui::ui::input_ui::build_notification_spans(&state)
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>();
            assert!(text.contains(expected), "{text}");
        }
    }
}

#[test]
fn test_reset_expiry_notification_stays_on_one_row() {
    let _lock = viewport_snapshot_test_lock();
    let hint = "2 resets available · expires 2099-05-01 00:00 UTC, expires 2099-06-01 00:00 UTC · /reset usage limits openai";
    for width in [30, 47, 80, 160] {
        let state = TestState {
            openai_reset_hint: Some(hint),
            ..Default::default()
        };
        let height = input_ui::notification_height(&state, width);
        assert!(height > 0);
        assert_eq!(height, 1);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                input_ui::draw_notification(frame, &state, Rect::new(0, 0, width, height))
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let rendered: String = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|cell| buffer[cell].symbol())
            .collect();
        assert!(rendered.starts_with("2 resets available"));
    }
}

#[test]
fn test_reset_notice_relative_expiry_render_and_removal() {
    let _lock = viewport_snapshot_test_lock();
    let expiry = chrono::Utc::now() + chrono::Duration::hours(74) + chrono::Duration::seconds(30);
    let usage = crate::usage::OpenAIUsageData {
        openai_reset_credits: Some(crate::usage::OpenAiResetCredits {
            available_count: 2,
            available_expirations: vec![Some(expiry.to_rfc3339())],
            account_label: None,
            ordinary_usage_allowed: Some(false),
        }),
        fetched_at: Some(std::time::Instant::now()),
        ..Default::default()
    };
    let hint = input_ui::openai_reset_status_hint(
        crate::tui::info_widget::AuthMethod::OpenAIOAuth,
        &usage,
        None,
    )
    .unwrap();
    assert_eq!(hint, "2 resets available · expires in 3d 2h · /reset");
    let mut state = TestState {
        openai_reset_hint: Some(Box::leak(hint.into_boxed_str())),
        ..Default::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(80, 3)).unwrap();
    terminal
        .draw(|frame| {
            input_ui::draw_notification(frame, &state, Rect::new(0, 1, 80, 1));
        })
        .unwrap();
    let rows: Vec<String> = (0..3)
        .map(|y| {
            (0..80)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect()
        })
        .collect();
    assert_eq!(
        rows[1].trim(),
        "2 resets available · expires in 3d 2h · /reset"
    );
    assert!(rows[0].trim().is_empty() && rows[2].trim().is_empty());
    println!("VISIBLE: {} [exactly one occupied row]", rows[1].trim());
    state.openai_reset_hint = None;
    assert_eq!(input_ui::notification_height(&state, 80), 0);
    terminal
        .draw(|frame| {
            input_ui::draw_notification(frame, &state, Rect::new(0, 1, 80, 1));
        })
        .unwrap();
    assert!(
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .all(|cell| cell.symbol() == " ")
    );
    println!("HIDDEN: notification height 0, no stale text left in rendered buffer");
}

#[test]
fn test_reset_expiry_notification_full_frame_uses_one_row() {
    let _lock = viewport_snapshot_test_lock();
    let hint = "2 resets available · expires 2099-05-01 00:00 UTC, expires 2099-06-01 00:00 UTC · /reset usage limits openai";
    for width in [30, 47, 80] {
        clear_flicker_frame_history_for_tests();
        let state = TestState {
            display_messages: vec![DisplayMessage::assistant("quota exhausted")],
            messages_version: 1,
            openai_reset_hint: Some(hint),
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
        terminal
            .draw(|frame| crate::tui::ui::draw(frame, &state))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let rendered: String = (0..24)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|cell| buffer[cell].symbol())
            .collect();
        let compact = rendered.split_whitespace().collect::<String>();
        assert!(
            compact.contains("2resetsavailable"),
            "reset details clipped at width {width}: {rendered}"
        );
    }
}
