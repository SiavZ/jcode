// Purpose: Check status labels, streaming spans, background tasks and response age.
// Invariants: Compare visible text and styles of the built spans.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/status_tests.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── crates/jcode-tui/src/tui/ui_input_status_rendering.rs
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;
use ratatui::style::Modifier;

#[test]
fn background_status_shows_the_task_pill_and_manage_hint() {
    let status = |foreground: &str, pill, selected, processing| {
        status_with_background_tasks(
            Line::from(foreground.to_string()),
            pill,
            selected,
            120,
            processing,
        )
        .to_string()
    };
    assert_eq!(
        status("thinking…", Some("2 shells"), false, true),
        "thinking… · 2 shells · ↓ to manage"
    );
    assert_eq!(
        status("idle tip", Some("1 background agent"), false, false),
        "1 background agent · ↓ to manage"
    );
    assert_eq!(
        status("idle tip", Some("1 shell"), true, false),
        "1 shell · enter to view tasks"
    );
    assert_eq!(status("thinking…", None, false, true), "thinking…");
    let selected = status_with_background_tasks(Line::from(""), Some("1 shell"), true, 120, false);
    assert!(
        selected.spans[0]
            .style
            .add_modifier
            .contains(Modifier::REVERSED)
    );
}

#[test]
fn background_status_fits_unicode_cells_and_keeps_background_visible() {
    for width in 0..120 {
        for processing in [false, true] {
            let line = status_with_background_tasks(
                Line::from("foreground 界 intent ".repeat(10)),
                Some("3 background tasks"),
                false,
                width,
                processing,
            );
            assert!(line.width() <= width, "width={width}: {line}");
            let text = line.to_string();
            assert!(!text.contains('\n') && !text.contains('\t'), "{text}");
            if width >= 40 {
                assert!(text.contains("3 background tasks"), "width={width}: {text}");
            }
            if (1..12).contains(&width) {
                assert!(text.ends_with('…'), "width={width}: {text}");
            }
        }
    }
}

#[test]
fn live_processing_line_uses_real_tokens_transport_and_tool_intent() {
    let mut status = crate::protocol::SwarmLiveStatus {
        phase: "running_tool".into(),
        elapsed_ms: 12_300,
        input_tokens: Some(12_345),
        output_tokens: Some(456),
        connection_type: Some("websocket/persistent-reuse".into()),
        tool_name: Some("bash".into()),
        tool_intent: Some("Verify 界\noutput".into()),
        ..Default::default()
    };
    let line = live_processing_status_line(&status, Some(0.0), "⠋");
    let text = line.to_string();
    assert!(
        text.contains("running bash… 12s · Verify 界 output"),
        "{text}"
    );
    let narrow = jcode_tui_render::truncate_line_with_ellipsis_to_width(&line, 24);
    assert!(narrow.to_string().contains("12s"), "{narrow}");
    assert!(narrow.width() <= 24);
    assert!(
        text.contains("↑12k ↓456") && text.contains("existing websocket") && text.contains("12s"),
        "{text}"
    );
    assert_eq!(line.spans[0].style.fg, Some(ai_color()));
    assert!(!text.contains('\n'));
    status.phase = "streaming".into();
    status.output_tps_milli = Some(12_500);
    status.status_detail = Some("opening websocket".into());
    let streaming_line = live_processing_status_line(&status, None, "⠋");
    let streaming_text = streaming_line.to_string();
    assert!(
        streaming_text.contains("streaming…") && streaming_text.contains("12.5 tps"),
        "{streaming_text}"
    );
    assert!(
        !streaming_text.contains("opening websocket"),
        "stale websocket-opening detail should not show once streaming: {streaming_text}"
    );
    let stalled_line = live_processing_status_line(&status, Some(5.0), "⠋");
    assert_eq!(stalled_line.spans[1].style.fg, Some(rgb(255, 193, 7)));
    status.stream_message_ended = true;
    let finalizing_text = live_processing_status_line(&status, Some(5.0), "⠋").to_string();
    assert!(!finalizing_text.contains("finalizing"), "{finalizing_text}");
    assert!(
        finalizing_text.contains("response received, waiting for server…"),
        "{finalizing_text}"
    );
    status.status_detail = Some(crate::protocol::turn_step_detail("saving response"));
    let step_text = live_processing_status_line(&status, Some(5.0), "⠋").to_string();
    assert!(step_text.contains("saving response…"), "{step_text}");
    assert!(!step_text.contains("turn-step"), "{step_text}");
    status.stream_message_ended = false;
    status.status_detail = None;
    status.input_tokens = None;
    status.output_tokens = None;
    status.connection_type = None;
    let text = live_processing_status_line(&status, None, "⠋").to_string();
    assert!(!text.contains('↑') && !text.contains("websocket"));
    status.phase = "stopped".into();
    status.stop_reason = Some("Rate limit\nretry later".into());
    let text = live_processing_status_line(&status, None, "⠋").to_string();
    assert!(text.contains("Rate limit retry later") && !text.contains('⠋'));
}

#[test]
fn running_tool_header_emphasizes_detail_over_tool_name() {
    let accent = Color::Rgb(12, 34, 56);
    let spans = running_tool_header_spans("*", "bash", "2m 5s", Some("cargo test"), accent);

    assert_eq!(spans.len(), 3);
    assert_eq!(spans[0].content.as_ref(), "*");
    assert_eq!(spans[0].style.fg, Some(accent));
    assert_eq!(spans[1].content.as_ref(), " running bash… 2m 5s");
    assert_eq!(spans[1].style.fg, Some(dim_color()));
    assert!(!spans[1].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(spans[2].content.as_ref(), " · cargo test");
    assert_eq!(spans[2].style.fg, Some(accent));
    assert!(spans[2].style.add_modifier.contains(Modifier::BOLD));
}

#[test]
fn session_history_warning_is_clear_and_occasional() {
    assert!(occasional_session_history_warning(249_999, 0, None, 100, 0).is_none());
    assert!(occasional_session_history_warning(300_000, 0, None, 63, 0).is_none());
    assert!(occasional_session_history_warning(300_000, 0, None, 100, 10).is_none());
    assert!(occasional_session_history_warning(199_999, 0, Some(200_000), 100, 0).is_none());
    assert!(occasional_session_history_warning(300_000, 0, Some(400_000), 100, 0).is_none());
    assert!(occasional_session_history_warning(450_000, 0, Some(400_000), 100, 0).is_none());

    let warning = occasional_session_history_warning(2_500_000, 4, Some(500_000), 100, 0)
        .expect("large sessions should get a brief reminder");
    assert!(warning.contains("Session history: 2.5M tokens processed and 4 compacts"));
    assert!(warning.contains("/clear starts fresh context"));
    assert!(!warning.contains("Context usage"));
}

#[test]
fn connection_phase_waiting_label_is_generic_response_wait() {
    assert_eq!(
        connection_phase_label(&ConnectionPhase::WaitingForResponse),
        "waiting for response"
    );
}

#[test]
fn streaming_liveness_label_shows_quiet_stream_warning_before_message_end() {
    assert_eq!(
        streaming_liveness_label("4.2s".to_string(), Some(3.4), false),
        "(no tokens 3s) · 4.2s"
    );
    assert_eq!(
        streaming_liveness_label("12.0s".to_string(), Some(12.1), false),
        "(stalled 12s) · 12.0s"
    );
}

#[test]
fn streaming_liveness_label_suppresses_quiet_stream_warning_after_message_end() {
    assert_eq!(
        streaming_liveness_label("4.2s".to_string(), Some(3.4), true),
        "4.2s"
    );
    assert_eq!(
        streaming_liveness_label("12.0s".to_string(), Some(12.1), true),
        "12.0s"
    );
}

#[test]
fn streaming_status_spans_keep_spinner_while_finalizing() {
    let spans = streaming_status_spans("⠋", "4.2s".to_string(), false, false, " · +1 queued");

    assert_eq!(spans.len(), 3);
    assert_eq!(spans[0].content.as_ref(), "⠋");
    assert_eq!(spans[1].content.as_ref(), " 4.2s");
    assert_eq!(spans[2].content.as_ref(), " · +1 queued");
}

#[test]
fn streaming_status_spans_keep_spinner_after_message_end_while_finalizing() {
    let spans = streaming_status_spans("⠋", "finalizing".to_string(), true, false, "");

    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].content.as_ref(), "⠋");
    assert_eq!(spans[1].content.as_ref(), " finalizing");
}

#[test]
fn push_queued_suffix_appends_only_when_present() {
    let mut spans: Vec<Span<'static>> = Vec::new();
    push_queued_suffix(&mut spans, "");
    assert!(spans.is_empty(), "empty suffix should add no span");

    push_queued_suffix(&mut spans, " · +2 queued");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].content.as_ref(), " · +2 queued");
    assert_eq!(spans[0].style.fg, Some(queued_color()));
}

#[test]
fn display_connection_type_uses_reader_friendly_labels() {
    assert_eq!(display_connection_type("https/sse"), "https");
    assert_eq!(
        display_connection_type("websocket/persistent-fresh"),
        "websocket"
    );
    assert_eq!(
        display_connection_type("websocket/persistent-reuse"),
        "existing websocket"
    );
}

#[test]
fn normalize_status_detail_uses_reader_friendly_labels() {
    assert_eq!(
        normalize_status_detail("fresh websocket").as_deref(),
        Some("opening websocket")
    );
    assert_eq!(
        normalize_status_detail("reusing websocket").as_deref(),
        Some("using existing websocket")
    );
    assert_eq!(
        normalize_status_detail("websocket healthcheck").as_deref(),
        Some("verifying websocket")
    );
    assert_eq!(
        normalize_status_detail("https fallback").as_deref(),
        Some("using https fallback")
    );
}

#[test]
fn collect_transport_context_labels_dedupes_overlapping_transport_text() {
    assert_eq!(
        collect_transport_context_labels(
            normalize_status_detail("reusing websocket"),
            Some(display_connection_type("websocket/persistent-reuse")),
            Some("OpenRouter".to_string())
        ),
        vec![
            "using existing websocket".to_string(),
            "via OpenRouter".to_string()
        ]
    );

    assert_eq!(
        collect_transport_context_labels(
            normalize_status_detail("https fallback"),
            Some(display_connection_type("https/sse")),
            None,
        ),
        vec!["using https fallback".to_string()]
    );
}

#[test]
fn format_last_response_age_only_shows_at_least_one_minute() {
    use super::status_rendering::format_last_response_age;
    use std::time::Duration;

    assert_eq!(format_last_response_age(Duration::from_secs(0)), None);
    assert_eq!(format_last_response_age(Duration::from_secs(59)), None);
    assert_eq!(
        format_last_response_age(Duration::from_secs(60)).as_deref(),
        Some("1 min ago")
    );
    assert_eq!(
        format_last_response_age(Duration::from_secs(35 * 60 + 42)).as_deref(),
        Some("35 min ago")
    );
    assert_eq!(
        format_last_response_age(Duration::from_secs(3600)).as_deref(),
        Some("1h ago")
    );
    assert_eq!(
        format_last_response_age(Duration::from_secs(3600 + 15 * 60)).as_deref(),
        Some("1h 15m ago")
    );
    assert_eq!(
        format_last_response_age(Duration::from_secs(86_400)).as_deref(),
        Some("1d ago")
    );
    assert_eq!(
        format_last_response_age(Duration::from_secs(2 * 86_400 + 3 * 3600)).as_deref(),
        Some("2d 3h ago")
    );
}

#[test]
fn serverless_wait_reports_elapsed_not_stream_liveness() {
    let status = crate::protocol::SwarmLiveStatus {
        phase: "serverless_wait".into(),
        elapsed_ms: 106_000,
        ..Default::default()
    };
    let text = live_processing_status_line(&status, Some(106.0), "⠋").to_string();
    assert!(
        text.contains("waiting for serverless reply… 1m 46s"),
        "{text}"
    );
    assert!(!text.contains("streaming") && !text.contains("tps"));
}
