// Purpose: Check response activity signals, first-event timing, fallback labels and cooldown cleanup.
// Invariants: Control events and later activity use distinct timeout rules. Successful connections clear normalized failure keys.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/transport_activity.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai/src/websocket_health.rs
// ├── external: std [test]
// └── external: tokio [test]

#[test]
fn test_websocket_activity_payload_detection() {
    assert!(is_websocket_activity_payload(
        r#"{"type":"response.created","response":{"id":"resp_1"}}"#
    ));
    assert!(is_websocket_activity_payload(
        r#"{"type":"response.reasoning.delta","delta":"thinking"}"#
    ));
    assert!(!is_websocket_activity_payload("not json"));
    assert!(!is_websocket_activity_payload(r#"{"foo":"bar"}"#));
}

#[test]
fn test_websocket_first_activity_payload_counts_typed_control_events() {
    assert!(is_websocket_first_activity_payload(
        r#"{"type":"rate_limits.updated"}"#
    ));
    assert!(is_websocket_first_activity_payload(
        r#"{"type":"session.created","session":{}}"#
    ));
    assert!(!is_websocket_first_activity_payload(r#"{"foo":"bar"}"#));
    assert!(!is_websocket_first_activity_payload("not json"));
}

#[test]
fn test_websocket_completion_timeout_is_long_enough_for_reasoning() {
    let timeout = std::hint::black_box(
        jcode_provider_openai::websocket_health::WEBSOCKET_COMPLETION_TIMEOUT_SECS,
    );
    assert!(
        timeout >= 120,
        "completion timeout regressed to {}s; reasoning models may need several minutes",
        timeout
    );
}

#[test]
fn test_stream_activity_event_treats_any_stream_event_as_activity() {
    assert!(is_stream_activity_event(&StreamEvent::ThinkingStart));
    assert!(is_stream_activity_event(&StreamEvent::ThinkingDelta(
        "working".to_string()
    )));
    assert!(is_stream_activity_event(&StreamEvent::TextDelta(
        "hello".to_string()
    )));
    assert!(is_stream_activity_event(&StreamEvent::MessageEnd {
        stop_reason: None
    }));
}

#[test]
fn test_websocket_activity_payload_counts_response_completed() {
    assert!(is_websocket_activity_payload(
        r#"{"type":"response.completed","response":{"status":"completed"}}"#
    ));
}

#[test]
fn test_websocket_activity_payload_counts_in_progress_events() {
    assert!(is_websocket_activity_payload(
        r#"{"type":"response.in_progress","response":{"status":"in_progress"}}"#
    ));
}

#[test]
fn test_websocket_activity_payload_ignores_non_response_events() {
    assert!(!is_websocket_activity_payload(
        r#"{"type":"session.created","session":{}}"#
    ));
    assert!(!is_websocket_activity_payload(
        r#"{"type":"rate_limits.updated"}"#
    ));
    assert!(!is_websocket_activity_payload(r#"not json at all"#));
}

#[test]
fn test_websocket_remaining_timeout_secs_uses_idle_time_budget() {
    let recent = Instant::now() - Duration::from_secs(2);
    let remaining = websocket_remaining_timeout_secs(recent, 8).expect("still within budget");
    assert!(
        (6..=7).contains(&remaining),
        "expected remaining idle budget near 6-7s, got {remaining}"
    );
}

#[test]
fn test_websocket_remaining_timeout_secs_expires_after_budget() {
    let expired = Instant::now() - Duration::from_secs(9);
    assert!(websocket_remaining_timeout_secs(expired, 8).is_none());
}

#[test]
fn test_websocket_next_activity_timeout_uses_request_start_before_first_event() {
    let ws_started_at = Instant::now() - Duration::from_secs(3);
    let last_api_activity_at = Instant::now() - Duration::from_secs(1);
    let remaining =
        websocket_next_activity_timeout_secs(ws_started_at, last_api_activity_at, false)
            .expect("first-event timeout should still be active");
    assert!(
        (5..=6).contains(&remaining),
        "expected first-event timeout near 5-6s, got {remaining}"
    );
}

#[test]
fn test_websocket_next_activity_timeout_resets_after_api_activity() {
    let ws_started_at = Instant::now() - Duration::from_secs(299);
    let last_api_activity_at = Instant::now() - Duration::from_secs(2);
    let remaining = websocket_next_activity_timeout_secs(ws_started_at, last_api_activity_at, true)
        .expect("idle timeout should use last activity, not total request age");
    assert!(
        remaining
            >= jcode_provider_openai::websocket_health::WEBSOCKET_COMPLETION_TIMEOUT_SECS
                .saturating_sub(3),
        "expected full idle budget to reset after activity, got {remaining}"
    );
}

#[test]
fn test_websocket_activity_timeout_kind_labels_first_and_next() {
    assert_eq!(websocket_activity_timeout_kind(false), "first");
    assert_eq!(websocket_activity_timeout_kind(true), "next");
}

#[test]
fn test_websocket_completion_timeout_extends_with_configured_idle_budget() {
    use crate::websocket_health::websocket_next_activity_timeout_secs_with_completion;
    // A custom completion budget larger than the default should be honored
    // once API activity has been seen (issue #434).
    let ws_started_at = Instant::now() - Duration::from_secs(400);
    let last_api_activity_at = Instant::now() - Duration::from_secs(2);
    let remaining = websocket_next_activity_timeout_secs_with_completion(
        ws_started_at,
        last_api_activity_at,
        true,
        600,
    )
    .expect("custom idle budget should still be active");
    assert!(
        remaining >= 595,
        "expected near-full 600s idle budget, got {remaining}"
    );
    // And an exhausted custom budget still expires.
    let stale_activity = Instant::now() - Duration::from_secs(601);
    assert!(
        websocket_next_activity_timeout_secs_with_completion(
            ws_started_at,
            stale_activity,
            true,
            600,
        )
        .is_none()
    );
}

#[test]
fn test_format_status_duration_uses_compact_human_labels() {
    assert_eq!(format_status_duration(Duration::from_secs(9)), "9s");
    assert_eq!(format_status_duration(Duration::from_secs(125)), "2m 5s");
    assert_eq!(format_status_duration(Duration::from_secs(7260)), "2h 1m");
}

#[test]
fn test_summarize_websocket_fallback_reason_classifies_common_failures() {
    assert_eq!(
        summarize_websocket_fallback_reason("WebSocket connect timed out after 8s"),
        "connect timeout"
    );
    assert_eq!(
        summarize_websocket_fallback_reason(
            "WebSocket stream timed out waiting for first websocket activity (8s)"
        ),
        "first response timeout"
    );
    assert_eq!(
        summarize_websocket_fallback_reason(
            "WebSocket stream timed out waiting for next websocket activity (300s)"
        ),
        "stream timeout"
    );
    assert_eq!(
        summarize_websocket_fallback_reason("server requested fallback"),
        "server requested https"
    );
    assert_eq!(
        summarize_websocket_fallback_reason("WebSocket stream closed before response.completed"),
        "stream closed early"
    );
}

#[test]
fn test_normalize_transport_model_trims_and_lowercases() {
    assert_eq!(
        normalize_transport_model("  GPT-5.4  "),
        Some("gpt-5.4".to_string())
    );
    assert_eq!(normalize_transport_model("   \t\n  "), None);
}

#[tokio::test]
async fn test_record_websocket_success_clears_normalized_keys() {
    let cooldowns = Arc::new(RwLock::new(HashMap::new()));
    let streaks = Arc::new(RwLock::new(HashMap::new()));
    let canonical = "gpt-5.4";

    record_websocket_fallback(
        &cooldowns,
        &streaks,
        canonical,
        WebsocketFallbackReason::StreamTimeout,
    )
    .await;
    assert!(
        websocket_cooldown_remaining(&cooldowns, canonical)
            .await
            .is_some()
    );

    record_websocket_success(&cooldowns, &streaks, " GPT-5.4 ").await;

    assert!(
        websocket_cooldown_remaining(&cooldowns, canonical)
            .await
            .is_none(),
        "success should clear normalized cooldown entries"
    );
    assert!(
        !streaks.read().await.contains_key(canonical),
        "success should clear normalized failure streak entries"
    );
}
