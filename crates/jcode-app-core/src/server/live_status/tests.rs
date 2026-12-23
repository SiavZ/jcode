// Purpose: Check status labels and usage accounting over retries, sparse reports, capture updates and tool gaps.
// Invariants: Reject stale counts and provider reason leakage. Throughput must exclude time spent running tools.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/live_status/tests.rs
// ├── crates/jcode-app-core/src/server/live_status.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

fn request() -> ServerEvent {
    serde_json::from_value(serde_json::json!({
        "type":"kv_cache_request", "system_static_hash":0, "tools_hash":0,
        "messages_hash":0, "message_count":0, "tool_count":0
    }))
    .unwrap()
}

#[test]
fn live_status_lifecycle_reasons_do_not_leak_provider_stop_tokens() {
    let id = "lifecycle-reason-regression";
    for token in ["tool_use", "end_turn"] {
        begin(id);
        observe(
            id,
            &ServerEvent::MessageEnd {
                stop_reason: Some(token.into()),
            },
        );
        finish(id, "ready", None);
        assert_eq!(
            snapshot(id).unwrap().stop_reason.as_deref(),
            Some("Waiting for work")
        );
        finish(id, "stopped", None);
        assert_eq!(
            snapshot(id).unwrap().stop_reason.as_deref(),
            Some("Stopped")
        );
    }
    begin(id);
    observe(id, &ServerEvent::Interrupted);
    finish(id, "stopped", None);
    assert_eq!(
        snapshot(id).unwrap().stop_reason.as_deref(),
        Some("Interrupted by user")
    );
    finish(id, "stopped", Some("Owner cancelled the deployment"));
    assert_eq!(
        snapshot(id).unwrap().stop_reason.as_deref(),
        Some("Owner cancelled the deployment")
    );
    forget(id);
}

#[test]
fn live_status_response_only_replaces_counts_without_turn_throughput() {
    use crate::protocol::UsagePricingStatus::{Metered, Partial};

    let start = Instant::now();
    let mut p = Projection::new(start);
    p.stream("streaming", start);
    let now = start + Duration::from_secs(1);
    let usage = |response_only, input, output, pricing| ServerEvent::TokenUsage {
        response_only,
        input,
        output,
        prompt_tokens: (pricing != Partial).then_some(input),
        cache_read_input: None,
        cache_creation_input: None,
        cache_write_ttls: None,
        pricing: Some(pricing),
        effective_budget: None,
    };
    let measured = Metered { nanos: 42 };
    p.observe(&usage(false, 100, 10, measured), now);
    assert_eq!(p.value.output_tps_milli, Some(10_000));
    p.observe(&request(), now);
    assert_eq!(p.value.input_tokens, None);
    assert_eq!(p.value.output_tokens, None);
    assert_eq!(p.value.output_tps_milli, None);

    p.observe(&usage(true, 12, 3, measured), now);
    assert_eq!(p.value.input_tokens, Some(12));
    assert_eq!(p.value.output_tokens, Some(3));
    assert_eq!(p.value.output_tps_milli, None);
    p.observe(&usage(true, 0, 0, Partial), now);
    assert_eq!(p.value.input_tokens, None);
    assert_eq!(p.value.output_tokens, None);
    p.observe(&usage(true, 0, 0, Metered { nanos: 0 }), now);
    assert_eq!(p.value.input_tokens, Some(0));
    assert_eq!(p.value.output_tokens, Some(0));

    // A subsequent local call cannot recover the missing remote rounds.
    p.observe(&request(), now);
    p.observe(&usage(false, 30, 2, measured), now);
    assert_eq!(p.value.output_tokens, Some(2));
    assert_eq!(p.value.output_tps_milli, None);
}

#[test]
fn live_status_capture_replaces_snapshots_only_within_one_call() {
    let capture = CaptureStatus::new();
    capture.usage(Some(20), None, true, false);
    capture.usage(Some(20), Some(3), false, false);
    assert_eq!(capture.snapshot().input_tokens, Some(20));
    assert_eq!(capture.snapshot().output_tokens, Some(3));
    capture.request();
    assert_eq!(capture.snapshot().input_tokens, None);
    assert_eq!(capture.snapshot().output_tokens, None);
    capture.usage(None, Some(1), true, false);
    assert_eq!(capture.snapshot().input_tokens, None);
    assert_eq!(capture.snapshot().output_tokens, Some(1));
}

#[test]
fn live_status_sparse_legacy_usage_does_not_rewind_or_decay() {
    let start = Instant::now();
    let mut p = Projection::new(start);
    p.stream("streaming", start);
    let usage = |input, output| ServerEvent::TokenUsage {
        input,
        output,
        response_only: false,
        prompt_tokens: None,
        pricing: None,
        cache_read_input: None,
        cache_creation_input: None,
        cache_write_ttls: None,
        effective_budget: None,
    };
    p.observe(&usage(0, 0), start);
    assert_eq!(p.value.output_tokens, None);
    p.observe(&usage(100, 20), start + Duration::from_secs(1));
    for (input, output) in [(0, 0), (100, 10), (100, 20)] {
        p.observe(&usage(input, output), start + Duration::from_secs(2));
        assert_eq!(p.value.output_tokens, Some(20));
        assert_eq!(p.value.output_tps_milli, Some(20_000));
    }
    p.observe(&usage(0, 25), start + Duration::from_secs(2));
    assert_eq!(p.value.input_tokens, Some(100));
    assert_eq!(p.value.output_tokens, Some(25));
    assert_eq!(p.value.output_tps_milli, Some(12_500));
}

#[test]
fn live_status_usage_gaps_can_only_be_repaired_before_the_next_request() {
    use crate::protocol::UsagePricingStatus::{Partial, Unpriced};
    let start = Instant::now();
    let now = start + Duration::from_secs(1);
    let usage = |output, pricing| ServerEvent::TokenUsage {
        input: 0,
        output,
        response_only: false,
        prompt_tokens: None,
        pricing: Some(pricing),
        cache_read_input: None,
        cache_creation_input: None,
        cache_write_ttls: None,
        effective_budget: None,
    };
    for early in [None, Some(0), Some(5)] {
        for repair in [false, true] {
            let mut p = Projection::new(start);
            p.stream("streaming", start);
            if let Some(output) = early {
                p.observe(&usage(output, Partial), now);
                assert_eq!(p.value.output_tps_milli, None);
            }
            p.observe(&ServerEvent::MessageEnd { stop_reason: None }, now);
            if repair {
                p.observe(&usage(4, Unpriced), now);
                assert_eq!(p.value.output_tps_milli, Some(4_000));
            }
            p.observe(&request(), now);
            p.stream("streaming", now);
            p.observe(&usage(6, Unpriced), now + Duration::from_secs(1));
            assert_eq!(p.value.output_tokens, Some(6));
            assert_eq!(p.value.output_tps_milli, repair.then_some(5_000));
        }
    }
}

#[test]
fn live_status_usage_resets_only_on_request_or_retry() {
    let now = Instant::now();
    let mut p = Projection::new(now);
    let usage = |output| ServerEvent::TokenUsage {
        response_only: false,
        prompt_tokens: Some(150),
        input: 100,
        output,
        cache_read_input: Some(50),
        cache_creation_input: None,
        pricing: None,
        cache_write_ttls: None,
        effective_budget: None,
    };
    p.observe(&request(), now);
    p.observe(&usage(20), now);
    assert_eq!(p.value.input_tokens, Some(150));
    p.observe(&usage(10), now);
    assert_eq!(p.total_output, 10);
    p.observe(
        &ServerEvent::ConnectionPhase {
            phase: "connecting".into(),
        },
        now,
    );
    p.observe(
        &ServerEvent::ToolDone {
            id: "native".into(),
            name: "search".into(),
            output: String::new(),
            error: None,
        },
        now,
    );
    p.observe(&usage(20), now);
    assert_eq!(p.total_output, 20);
    p.observe(&request(), now);
    p.observe(&usage(5), now);
    assert_eq!(p.total_output, 25);
    p.observe(&usage(2), now);
    assert_eq!(p.total_output, 22);
    p.observe(&usage(5), now);
    p.observe(&ServerEvent::RetryRollback { attempt: 1, max: 2 }, now);
    p.observe(&usage(5), now);
    assert_eq!(p.total_output, 30);
}

#[test]
fn live_status_projects_counts_and_excludes_tool_time_from_tps() {
    let start = Instant::now();
    let mut p = Projection::new(start);
    p.observe(
        &ServerEvent::ConnectionType {
            cache: None,
            connection: "websocket".into(),
        },
        start,
    );
    p.observe(
        &ServerEvent::ConnectionPhase {
            phase: "streaming".into(),
        },
        start,
    );
    p.observe(
        &ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input: 1200,
            output: 20,
            cache_read_input: Some(900),
            cache_creation_input: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
        },
        start + Duration::from_secs(2),
    );
    assert_eq!(p.value.output_tps_milli, Some(10000));
    assert_eq!(p.value.input_tokens, Some(1200)); // Not input + cache + output.
    p.observe(
        &ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input: 1200,
            output: 20,
            cache_read_input: None,
            cache_creation_input: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
        },
        start + Duration::from_secs(2),
    );
    assert_eq!(p.total_output, 20); // Duplicate final usage isn't counted twice.
    p.observe(
        &ServerEvent::MessageEnd {
            stop_reason: Some("tool_use".into()),
        },
        start + Duration::from_secs(2),
    );
    p.observe(
        &ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input: 1200,
            output: 20,
            cache_read_input: None,
            cache_creation_input: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
        },
        start + Duration::from_secs(2),
    );
    assert_eq!(p.total_output, 20); // MessageEnd precedes the final usage event.
    p.observe(
        &ServerEvent::ToolStart {
            id: "t".into(),
            name: "bash".into(),
        },
        start + Duration::from_secs(2),
    );
    p.observe(
        &ServerEvent::ToolInput {
            id: Some("t".into()),
            delta: r#"{"intent":"Run tests"}"#.into(),
        },
        start + Duration::from_secs(2),
    );
    p.observe(
        &ServerEvent::ToolExec {
            id: "t".into(),
            name: "bash".into(),
        },
        start + Duration::from_secs(2),
    );
    assert_eq!(p.value.tool_intent.as_deref(), Some("Run tests"));
    p.observe(
        &ServerEvent::ToolDone {
            id: "t".into(),
            name: "bash".into(),
            output: "ok".into(),
            error: None,
        },
        start + Duration::from_secs(102),
    );
    p.observe(&request(), start + Duration::from_secs(102));
    p.observe(
        &ServerEvent::ConnectionPhase {
            phase: "streaming".into(),
        },
        start + Duration::from_secs(102),
    );
    p.observe(
        &ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input: 1300,
            output: 10,
            cache_read_input: None,
            cache_creation_input: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
        },
        start + Duration::from_secs(103),
    );
    assert_eq!(p.value.output_tps_milli, Some(10000));
    assert_eq!(
        p.snapshot(start + Duration::from_secs(103)).elapsed_ms,
        103000
    );
    assert_eq!(p.value.connection_type.as_deref(), Some("websocket"));
}

#[test]
fn live_status_new_turn_has_no_invented_or_stale_telemetry() {
    let p = Projection::new(Instant::now());
    assert_eq!(p.value.input_tokens, None);
    assert_eq!(p.value.output_tokens, None);
    assert_eq!(p.value.connection_type, None);
    assert_eq!(p.value.output_tps_milli, None);
    assert_eq!(p.value.tool_intent, None);
}
