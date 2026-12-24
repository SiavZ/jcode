// Purpose: Test replay visibility, ordered forwarding and cancellation of one tracked attempt.
// Invariants: Cancellation tests fail after a bounded wait instead of hanging.
// Outbound module/file tree:
// crates/jcode-provider-core/src/attempt_tracker/tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn queued_effects_stop_replay_after_forwarding_in_order() {
    for event in [
        StreamEvent::GeneratedImage {
            id: "image".into(),
            path: "test".into(),
            metadata_path: None,
            output_format: "png".into(),
            revised_prompt: None,
        },
        StreamEvent::NativeToolCall {
            request_id: "n".into(),
            tool_name: "write".into(),
            input: serde_json::json!({}),
        },
        StreamEvent::ToolResult {
            tool_use_id: "x".into(),
            content: "already ran".into(),
            is_error: true,
        },
        StreamEvent::ProviderNative {
            provider: "new".into(),
            item: serde_json::json!({"type":"action"}),
        },
        StreamEvent::MessageEnd { stop_reason: None },
    ] {
        let (outer, mut rx) = mpsc::channel(4);
        let (attempt, guard) = track_attempt_output(outer.clone());
        attempt.send(Ok(event)).await.unwrap();
        drop(attempt);
        assert_eq!(
            guard
                .finish_checked(&outer, Some("503 connection reset"))
                .await,
            None
        );
        assert!(rx.recv().await.unwrap().is_ok());
        let error = rx.recv().await.unwrap().unwrap_err();
        assert_eq!(
            crate::recovery::turn_stop(&error.to_string()),
            Some(crate::recovery::TurnStop::CommittedWork)
        );
        assert!(rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn draft_and_search_output_can_rollback_but_terminal_delivery_cannot() {
    let (outer, mut rx) = mpsc::channel(12);
    for event in [
        StreamEvent::TextDelta("draft".into()),
        StreamEvent::ToolUseStart {
            id: "unexecuted".into(),
            name: "write".into(),
        },
        StreamEvent::ProviderNative {
            provider: "openai".into(),
            item: serde_json::json!({"type":"web_search_call"}),
        },
        StreamEvent::ProviderNative {
            provider: "anthropic".into(),
            item: serde_json::json!({"type":"server_tool_use","name":"web_search"}),
        },
    ] {
        let (attempt, guard) = track_attempt_output(outer.clone());
        attempt.send(Ok(event)).await.unwrap();
        drop(attempt);
        assert_eq!(
            guard.finish_checked(&outer, Some("connection reset")).await,
            Some(true)
        );
        assert!(rx.recv().await.unwrap().is_ok());
    }
    let (attempt, guard) = track_attempt_output(outer.clone());
    attempt
        .send(Ok(StreamEvent::Error {
            message: "already sent".into(),
            retry_after_secs: None,
        }))
        .await
        .unwrap();
    drop(attempt);
    assert_eq!(
        guard.finish_checked(&outer, Some("stream error")).await,
        None
    );
    assert!(matches!(
        rx.recv().await,
        Some(Ok(StreamEvent::Error { .. }))
    ));
    assert!(rx.try_recv().is_err(), "do not report twice");
}

#[tokio::test]
async fn backoff_ends_on_consumer_drop() {
    use std::time::Duration;
    let (outer, rx) = mpsc::channel(1);
    let wait = wait_to_retry(&outer, Duration::from_secs(60));
    tokio::pin!(wait);
    assert!(futures::poll!(&mut wait).is_pending());
    drop(rx);
    assert!(
        !tokio::time::timeout(Duration::from_secs(1), wait)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn tracker_cancellation_consumer_drop_closes_idle_attempt() {
    let (outer_tx, outer_rx) = mpsc::channel::<Result<StreamEvent>>(1);
    let (attempt_tx, guard) = track_attempt_output(outer_tx);
    drop(outer_rx);
    tokio::time::timeout(std::time::Duration::from_millis(100), attempt_tx.closed())
        .await
        .expect("consumer drop must close the attempt even without another event");
    drop(attempt_tx);
    assert!(!guard.finish().await);
}

#[tokio::test]
async fn tracker_cancellation_guard_drop_stops_idle_forwarder() {
    let (outer_tx, _outer_rx) = mpsc::channel::<Result<StreamEvent>>(1);
    let (attempt_tx, guard) = track_attempt_output(outer_tx);
    drop(guard);
    tokio::time::timeout(std::time::Duration::from_millis(100), attempt_tx.closed())
        .await
        .expect("abandoning an attempt must not leave a detached forwarder");
}

#[test]
fn text_and_tool_events_are_replay_visible() {
    assert!(stream_event_is_replay_visible(&StreamEvent::TextDelta(
        "hi".into()
    )));
    assert!(stream_event_is_replay_visible(&StreamEvent::ToolUseStart {
        id: "t1".into(),
        name: "bash".into(),
    }));
    assert!(stream_event_is_replay_visible(&StreamEvent::ThinkingDelta(
        "hmm".into()
    )));
    assert!(stream_event_is_replay_visible(&StreamEvent::MessageEnd {
        stop_reason: None,
    }));
}

#[test]
fn keyed_tool_events_are_replay_visible() {
    for event in [
        StreamEvent::ToolInputDeltaFor {
            id: "a".into(),
            delta: "{".into(),
        },
        StreamEvent::ToolUseEndFor { id: "a".into() },
        StreamEvent::ToolUseSignatureFor {
            id: "a".into(),
            signature: "sig".into(),
        },
    ] {
        assert!(stream_event_is_replay_visible(&event), "{event:?}");
    }
}

#[test]
fn model_metadata_requires_rollback_even_without_text() {
    assert!(stream_event_is_replay_visible(
        &StreamEvent::ResolvedModel {
            model: "actual-upstream-model".into(),
        }
    ));
}

#[test]
fn status_events_are_not_replay_visible() {
    assert!(!stream_event_is_replay_visible(
        &StreamEvent::ConnectionPhase {
            phase: jcode_message_types::ConnectionPhase::Connecting,
        }
    ));
    assert!(!stream_event_is_replay_visible(
        &StreamEvent::StatusDetail {
            detail: "https".into(),
        }
    ));
    assert!(!stream_event_is_replay_visible(
        &StreamEvent::RetryRollback { attempt: 1, max: 3 }
    ));
}

#[test]
fn usage_without_text_requires_an_attempt_boundary_but_is_safe_to_retry() {
    for event in [
        StreamEvent::TokenUsage {
            input_tokens: Some(1),
            output_tokens: Some(2),
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
        },
        StreamEvent::MeteredCost(None),
        StreamEvent::ServiceTier {
            tier: "priority".into(),
            requested: None,
        },
        StreamEvent::CacheWriteTtls(Default::default()),
    ] {
        assert!(stream_event_is_replay_visible(&event));
        assert!(!stream_event_commits_work(&event));
    }
}

#[test]
fn gemini_thoughts_and_tool_search_are_not_work() {
    let commits = |kind: &str| {
        stream_event_commits_work(&StreamEvent::ProviderNative {
            provider: "gemini".into(),
            item: serde_json::json!({ "type": kind }),
        })
    };
    for kind in ["thought", "tool_search_call", "tool_search_result"] {
        assert!(!commits(kind), "{kind}");
    }
    assert!(commits("code_execution_call"));
}

#[tokio::test]
async fn tracker_forwards_in_order_and_reports_output() {
    let (outer_tx, mut outer_rx) = mpsc::channel::<Result<StreamEvent>>(8);
    let (attempt_tx, guard) = track_attempt_output(outer_tx.clone());

    attempt_tx
        .send(Ok(StreamEvent::ConnectionPhase {
            phase: jcode_message_types::ConnectionPhase::Connecting,
        }))
        .await
        .unwrap();
    attempt_tx
        .send(Ok(StreamEvent::TextDelta("partial".into())))
        .await
        .unwrap();
    drop(attempt_tx);

    // Guard must report output and only resolve after both events are
    // forwarded, so a rollback sent afterwards is ordered behind them.
    assert!(guard.finish().await);
    let _ = outer_tx
        .send(Ok(StreamEvent::RetryRollback { attempt: 1, max: 3 }))
        .await;

    let first = outer_rx.recv().await.unwrap().unwrap();
    assert!(matches!(first, StreamEvent::ConnectionPhase { .. }));
    let second = outer_rx.recv().await.unwrap().unwrap();
    assert!(matches!(second, StreamEvent::TextDelta(t) if t == "partial"));
    let third = outer_rx.recv().await.unwrap().unwrap();
    assert!(matches!(
        third,
        StreamEvent::RetryRollback { attempt: 1, max: 3 }
    ));
}

#[tokio::test]
async fn tracker_reports_no_output_for_status_only_attempt() {
    let (outer_tx, _outer_rx) = mpsc::channel::<Result<StreamEvent>>(8);
    let (attempt_tx, guard) = track_attempt_output(outer_tx);
    attempt_tx
        .send(Ok(StreamEvent::ConnectionPhase {
            phase: jcode_message_types::ConnectionPhase::Connecting,
        }))
        .await
        .unwrap();
    drop(attempt_tx);
    assert!(!guard.finish().await);
}

#[test]
fn backoff_delay_is_jittered_exponential() {
    for attempt in 1..=3u32 {
        let base = 1000u64;
        let exp = base * (1 << (attempt - 1));
        let lo = (exp as f64 * 0.8) as u64;
        let hi = (exp as f64 * 1.2) as u64 + 1;
        for _ in 0..50 {
            let d = retry_backoff_delay(attempt, base).as_millis() as u64;
            assert!(
                (lo..=hi).contains(&d),
                "attempt {attempt}: delay {d} outside [{lo}, {hi}]"
            );
        }
    }
}
