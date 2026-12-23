// Purpose: Check error chains, online budgets, restoration and cancellation using controlled probes.
// Invariants: Do not retry deterministic failures, committed operations or ambiguous tool callbacks.
// Outbound module/file tree:
// crates/jcode-app-core/src/network_retry/tests.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/network_retry/classification.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn cyber_policy_requires_a_provider_code_not_prose() {
    for message in [
        "invalid_request (cyber_policy): This content was flagged for possible cybersecurity risk.",
        "Stream error: invalid_request_error (cyber_policy): rejected",
        "cyber_policy: rejected",
        r#"OpenAI API error 400 Bad Request: {"error":{"code":"cyber_policy","message":"rejected"}}"#,
        "turn failed (502 Bad Gateway): turn execution or persistence failed: invalid_request (cyber_policy): rejected",
    ] {
        assert!(is_cyber_policy_error(message), "{message}");
    }
    for message in [
        "invalid_request (content_policy_violation): rejected",
        "invalid_request (cyber_policy_other): rejected",
        "invalid_request_error: This content was flagged for possible cybersecurity risk.",
        "tool error: invalid_request (cyber_policy): rejected",
        r#"{"error":{"code":"other","message":"invalid_request (cyber_policy): rejected"}}"#,
        "turn failed (502 Bad Gateway): turn execution or persistence failed: hosted turn not replayable: invalid_request (cyber_policy): rejected",
    ] {
        assert!(!is_cyber_policy_error(message), "{message}");
    }
    assert!(classify_message("invalid_request (cyber_policy): connection reset").is_none());
}

#[tokio::test(start_paused = true)]
async fn restoration_needs_an_offline_probe_then_a_verified_change() {
    use std::future::ready;
    use test_hooks::{TestNetworkHooks, with_test_network_hooks};
    fn require_send(_: impl Send) {}
    require_send(wait_for_connectivity_restoration());
    let hooks = TestNetworkHooks::from_probe_sequence(vec![false, false, true]);
    let mut probes = 0;
    let probe = hooks.probe.clone();
    let start = tokio::time::Instant::now();
    with_test_network_hooks(
        hooks,
        wait_until_online_with(true, || {
            probes += 1;
            ready(probe())
        }),
    )
    .await;
    assert_eq!(probes, 3, "the first hint did not restore connectivity");
    assert_eq!(start.elapsed(), Duration::ZERO);
    let provider_only = wait_until_online_with(true, || ready(true));
    assert!(
        tokio::time::timeout(Duration::from_secs(60), provider_only)
            .await
            .is_err()
    );
}

#[test]
fn native_tool_request_must_have_a_unique_id_and_live_receiver() {
    let mut requests = NativeToolRequests::default();
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    assert!(requests.claim("", Some(tx.clone())).is_err());
    assert!(requests.claim("no-channel", None).is_err());
    assert!(requests.claim("once", Some(tx.clone())).is_ok());
    assert!(requests.claim("once", Some(tx.clone())).is_err());
    drop(rx);
    assert!(requests.claim("closed", Some(tx)).is_err());
}

#[test]
fn classifies_common_network_errors() {
    assert!(classify_message("connection reset by peer").is_some());
    assert!(
        classify_message(&format!(
            "{HOSTED_RETRIES_EXHAUSTED}: connection reset by peer"
        ))
        .is_none()
    );
    assert!(classify_message("temporary failure in name resolution").is_some());
    assert!(classify_message("network is unreachable").is_some());
    assert!(classify_message("401 unauthorized").is_none());
}

#[test]
fn gateway_completion_fence_beats_network_source_chain() {
    for marker in [
        jcode_tool_types::UnknownToolOutcome::MARKER,
        INFERENCE_NO_REPLAY,
        "hosted turn outcome unknown:",
        HOSTED_NO_REPLAY,
        HOSTED_RETRIES_EXHAUSTED,
    ] {
        let error = anyhow::anyhow!("connection reset by peer").context(marker);
        assert!(classify_network_interruption(error.as_ref()).is_none());
        assert!(classify_message(&format!("{error:#}")).is_none());
    }
}

/// Real error strings harvested from ~/.jcode/logs. Every wifi-outage
/// shape observed in the wild must classify as a network interruption so
/// the wait-for-network path engages instead of failing the turn.
#[test]
fn classifies_real_world_outage_errors() {
    let real_errors = [
        // DNS failure: wifi down when a new request starts, or link up
        // before DHCP delivers DNS servers.
        "Failed to send request to Anthropic API: error sending request for url \
         (https://api.anthropic.com/v1/messages): client error (Connect): dns error: \
         failed to lookup address information: Name or service not known",
        "error sending request for url (https://models.dev/api.json): client error \
         (Connect): dns error: failed to lookup address information: Temporary failure \
         in name resolution",
        // Stale pooled HTTP/2 connection dying after an outage.
        "Failed to send request to Anthropic API: error sending request for url \
         (https://api.anthropic.com/v1/messages): client error (SendRequest): \
         http2 error: keep-alive timed out: operation timed out",
        // Wi-Fi roam between access points mid-request.
        "Failed to send request to Anthropic API: error sending request for url \
         (https://api.anthropic.com/v1/messages?beta=true): client error (SendRequest): \
         http2 error: stream error received: unspecific protocol error detected",
        // rustls abrupt-close shape (docs URL spells "unexpected-eof" so
        // the plain "unexpected eof" marker never matched it).
        "error sending request for url (https://generativelanguage.googleapis.com/v1beta/models): \
         client error (SendRequest): connection error: peer closed connection without \
         sending TLS close_notify: https://docs.rs/rustls/latest/rustls/manual/_03_howto/index.html#unexpected-eof",
        // Connect-phase timeout.
        "error sending request for url (https://html.duckduckgo.com/html/): \
         client error (Connect): operation timed out",
        // Connection-level timeout on an established connection.
        "error sending request for url (https://dblp.org/search/author/api): \
         client error (SendRequest): connection error: timed out",
        // TLS handshake dying mid-outage.
        "error sending request for url (https://generativelanguage.googleapis.com/v1beta/models): \
         client error (Connect): tls handshake eof",
        // Body cut off mid-stream.
        "error decoding response body: request or response body error: operation timed out",
    ];
    for error in real_errors {
        assert!(
            classify_message(error).is_some(),
            "should classify as network interruption: {error}"
        );
    }
}

/// Deterministic failures must NOT trigger the wait-for-network path,
/// otherwise a bad API key or exhausted quota would hang forever waiting
/// for connectivity that is already fine.
#[test]
fn does_not_classify_deterministic_failures() {
    let deterministic = [
        "401 unauthorized",
        "403 forbidden: permission_denied",
        "invalid x-api-key",
        "404 not_found_error: model: claude-fable-5",
        "insufficient_quota: your credit balance is too low",
        "400 bad request: context length exceeded",
        "content_policy_violation",
    ];
    for error in deterministic {
        assert!(
            classify_message(error).is_none(),
            "should NOT classify as network interruption: {error}"
        );
    }
}

#[test]
fn classifies_wrapped_provider_send_errors() {
    let wrapped = [
        "Failed to send Antigravity generateContent request",
        "Failed to send request to Anthropic API",
        "Failed to send OpenAI-compatible chat request",
        "Failed to send request to OpenAI API",
        "Failed to send request to Claude API",
        "Failed to send Cursor agent request headers",
        "Network is down",
        "Software caused connection abort",
        "Network unstable: retrying",
    ];
    for error in wrapped {
        assert!(
            classify_message(error).is_some(),
            "should classify wrapped transport send failure: {error}"
        );
    }
}

#[test]
fn excludes_stream_idle_timeouts_and_http_errors() {
    let excluded = [
        "Stream read timeout: no data received for 180s",
        "Timed out waiting for next WebSocket activity after 180s",
        "Request did not complete within 180s",
        "429 Too Many Requests: upstream timeout",
        "401 Unauthorized: not connected",
        "400 Bad Request: parameter timeout invalid",
    ];
    for error in excluded {
        assert!(
            classify_message(error).is_none(),
            "should NOT classify as network disconnect: {error}"
        );
    }
}

#[test]
fn waiting_for_network_connection_phase_roundtrip() {
    let phase = waiting_for_network_connection_phase("listening via ip monitor");
    assert_eq!(
        parse_waiting_for_network_connection_phase(&phase).as_deref(),
        Some("listening via ip monitor")
    );
    assert!(parse_waiting_for_network_connection_phase(WAITING_FOR_NETWORK_PHASE_PREFIX).is_some());
    assert!(parse_waiting_for_network_connection_phase("connecting").is_none());
}

#[tokio::test]
async fn recovery_tracker_waits_for_offline_then_resets_online_budget() {
    let hooks = test_hooks::TestNetworkHooks::from_probe_sequence(vec![
        true,  // online retry 1
        true,  // online retry 2
        false, // offline detected
        false, // still offline after first wait
        true,  // restored!
        true,  // post-restore online retry 1 (budget was reset!)
        true,  // post-restore online retry 2
        true,  // post-restore online retry 3
        true,  // 4th consecutive online failure -> exhausted
    ]);

    test_hooks::with_test_network_hooks(hooks, async {
        let mut tracker = NetworkRecoveryTracker::new();
        let mut notices = Vec::new();

        assert_eq!(
            tracker
                .wait_for_recovery(
                    false,
                    std::future::pending(),
                    |n| notices.push(n),
                    Duration::from_secs(10),
                    || {},
                )
                .await,
            NetworkRecoveryOutcome::RetryingWhileOnline {
                attempt: 1,
                max: MAX_ONLINE_NETWORK_RETRIES,
            }
        );
        assert_eq!(
            tracker
                .wait_for_recovery(
                    false,
                    std::future::pending(),
                    |n| notices.push(n),
                    Duration::from_secs(10),
                    || {},
                )
                .await,
            NetworkRecoveryOutcome::RetryingWhileOnline {
                attempt: 2,
                max: MAX_ONLINE_NETWORK_RETRIES,
            }
        );
        assert_eq!(
            tracker
                .wait_for_recovery(
                    false,
                    std::future::pending(),
                    |n| notices.push(n),
                    Duration::from_secs(10),
                    || {},
                )
                .await,
            NetworkRecoveryOutcome::RestoredAfterOffline
        );
        assert!(
            notices
                .iter()
                .any(|n| matches!(n, NetworkWaitNotice::Offline { .. })),
            "offline transition should emit NetworkWaitNotice::Offline"
        );

        for expected_attempt in 1..=MAX_ONLINE_NETWORK_RETRIES {
            assert_eq!(
                tracker
                    .wait_for_recovery(
                        false,
                        std::future::pending(),
                        |_| {},
                        Duration::from_secs(10),
                        || {},
                    )
                    .await,
                NetworkRecoveryOutcome::RetryingWhileOnline {
                    attempt: expected_attempt,
                    max: MAX_ONLINE_NETWORK_RETRIES,
                }
            );
        }
        assert_eq!(
            tracker
                .wait_for_recovery(
                    false,
                    std::future::pending(),
                    |_| {},
                    Duration::from_secs(10),
                    || {},
                )
                .await,
            NetworkRecoveryOutcome::OnlineRetryBudgetExhausted {
                max: MAX_ONLINE_NETWORK_RETRIES,
            }
        );
    })
    .await;
}

#[tokio::test]
async fn recovery_tracker_honors_cancellation_mid_offline_wait() {
    let waiting_started = std::sync::Arc::new(tokio::sync::Notify::new());
    let waiting_started_for_wait = waiting_started.clone();
    let cancel = std::sync::Arc::new(tokio::sync::Notify::new());
    let cancel_for_wait = cancel.clone();

    let hooks = test_hooks::TestNetworkHooks {
        probe: std::sync::Arc::new(|| false),
        wait: std::sync::Arc::new(move |_| {
            let started = waiting_started_for_wait.clone();
            Box::pin(async move {
                started.notify_one();
                std::future::pending::<bool>().await
            })
        }),
        online_backoff: Duration::from_millis(1),
    };

    let handle = tokio::spawn(test_hooks::with_test_network_hooks(hooks, async move {
        let mut tracker = NetworkRecoveryTracker::new();
        let cancel_fut = cancel_for_wait.notified();
        tokio::pin!(cancel_fut);
        tracker
            .wait_for_recovery(false, cancel_fut, |_| {}, Duration::from_secs(10), || {})
            .await
    }));

    waiting_started.notified().await;
    cancel.notify_one();
    let outcome = handle.await.expect("recovery task should join cleanly");
    assert_eq!(outcome, NetworkRecoveryOutcome::Cancelled);
}
