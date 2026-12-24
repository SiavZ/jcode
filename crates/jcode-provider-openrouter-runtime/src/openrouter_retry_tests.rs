//! Purpose: Exercise stream retries, backoff, cancellation and rollback with loopback fixtures.
//! Invariants: Rate-limit hints survive classification, billing failures stay fatal, cancellation stops retries and rolled-back text stays out of the final answer.
//! Outbound module/file tree:
//! crates/jcode-provider-openrouter-runtime/src/openrouter_retry_tests.rs
//! ├── crates/jcode-message-types/src/lib.rs
//! ├── crates/jcode-provider-core/src/retry_after.rs
//! ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
//! ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
//! ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
//! ├── external: reqwest [test]
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! └── external: tokio [test]
use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Openference answers 429 with the requested delay only in the JSON
/// body (`retry_after_seconds: 2`, `max_rpm: 25`) and no `Retry-After`
/// header. The stream path must classify the response as retryable and
/// carry the exact 2s to the retry loop's delay selection instead of
/// falling back to jittered exponential backoff, and the hint must point
/// at the rate limit, not the network.
#[test]
fn openference_429_body_delay_flows_to_retry_loop() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let body = r#"{"error":"Rate limit exceeded. Too many requests per minute.","type":"rate_limit_error","code":"rate_limit_exceeded","retry_after_seconds":2,"max_rpm":25}"#;
        let response = format!(
            "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind rate limit server");
        let addr = listener.local_addr().expect("rate limit server addr");
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept rate limited request");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("set read timeout");
            let mut request = vec![0u8; 65536];
            let _ = stream.read(&mut request);
            stream.write_all(response.as_bytes()).expect("write 429");
        });
        let api_base = format!("http://{addr}/v1");

        let (tx, _rx) = mpsc::channel(16);
        let err = stream_response(
            Client::new(),
            api_base,
            ProviderAuth::None {
                label: "test".to_string(),
            },
            false,
            "conv",
            &mut serde_json::json!({"model": "glm-5.3", "messages": [], "stream": true}),
            false, // No output-limit correction.
            false, // Not Azure Responses.
            tx,
            Arc::new(Mutex::new(None)),
            "glm-5.3".to_string(),
            false, // Exercise chat-completions, not the Responses API.
            &mut AttemptUsage::default(),
        )
        .await
        .expect_err("429 must surface as an error");

        let error_str = format!("{err:#}");
        assert!(error_str.contains("status: 429"), "{error_str}");
        // The retry loop classifies this exact formatted error before
        // deciding, so the body-only delay must not change retryability.
        assert!(
            is_retryable_error(&error_str.to_lowercase()),
            "429 with body-only delay must be retried"
        );
        assert!(
            error_str.contains("rate limited"),
            "429 hint must name the rate limit: {error_str}"
        );
        assert!(
            !error_str.contains("network connectivity"),
            "429 is not a connectivity problem: {error_str}"
        );
        // The exact server-requested 2s must be recoverable by the outer
        // loop's retry_after_from_error, not replaced by default backoff.
        let delay =
            jcode_provider_core::retry_after::retry_after_from_error(&err).expect("hint");
        assert!(delay <= Duration::from_secs(2), "{delay:?}");
        assert!(delay > Duration::from_millis(1500), "{delay:?}");
    });
}

/// A resettable billing 402 must stay fatal for the retry loop (retrying
/// against an exhausted balance is futile), but the server's reset delay
/// and the billing hint must survive in the surfaced error so consumers
/// can hold the turn until the allowance resets.
#[test]
fn billing_402_stays_fatal_but_carries_reset_delay() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let body = r#"{"error":"Insufficient credits. Your daily allowance resets soon.","retry_after_seconds":30}"#;
        let response = format!(
            "HTTP/1.1 402 Payment Required\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind billing server");
        let addr = listener.local_addr().expect("billing server addr");
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept billing request");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("set read timeout");
            let mut request = vec![0u8; 65536];
            let _ = stream.read(&mut request);
            stream.write_all(response.as_bytes()).expect("write 402");
        });
        let api_base = format!("http://{addr}/v1");

        let (tx, _rx) = mpsc::channel(16);
        let err = stream_response(
            Client::new(),
            api_base,
            ProviderAuth::None {
                label: "test".to_string(),
            },
            false,
            "conv",
            &mut serde_json::json!({"model": "glm-5.3", "messages": [], "stream": true}),
            false, // No output-limit correction.
            false, // Not Azure Responses.
            tx,
            Arc::new(Mutex::new(None)),
            "glm-5.3".to_string(),
            false, // Exercise chat-completions, not the Responses API.
            &mut AttemptUsage::default(),
        )
        .await
        .expect_err("402 must surface as an error");

        let error_str = format!("{err:#}");
        assert!(error_str.contains("status: 402"), "{error_str}");
        assert!(
            !is_retryable_error(&error_str.to_lowercase()),
            "billing 402 must stay fatal for the retry loop"
        );
        assert!(error_str.contains("billing limit"), "{error_str}");
        assert!(
            error_str.contains("may recover after its reset time"),
            "{error_str}"
        );
        assert!(
            !error_str.contains("network connectivity"),
            "402 is not a connectivity problem: {error_str}"
        );
        // The reset delay survives in the chain for consumers that hold
        // the turn instead of surfacing it as a hard failure.
        let delay =
            jcode_provider_core::retry_after::retry_after_from_error(&err).expect("hint");
        assert!(delay <= Duration::from_secs(30), "{delay:?}");
        assert!(delay > Duration::from_secs(29), "{delay:?}");
    });
}

/// A provider asking for 60s must get 60s, not the 30s default backoff
/// cap, or the resend draws another 429. The hint promises exactly this.
#[test]
fn retry_after_is_honored_past_the_backoff_cap() {
    let cap = Duration::from_secs(30);
    assert_eq!(
        retry_wait(1, Some(Duration::from_secs(60)), cap),
        Duration::from_secs(60)
    );
    assert_eq!(
        retry_wait(1, Some(Duration::from_secs(600)), cap),
        jcode_provider_core::retry_after::MAX_RETRY_AFTER
    );
    assert!(retry_wait(10, None, cap) <= cap);
    assert_eq!(
        jcode_provider_core::retry_after::MAX_RETRY_AFTER,
        Duration::from_secs(60),
        "RATE_LIMIT_HINT names this bound"
    );
    assert!(RATE_LIMIT_HINT.contains("up to 60s"));
}

/// Dropping the consumer's receiver cancels the turn: the retry loop must
/// stop without burning the remaining attempts or sitting out the backoff
/// wait against a server that keeps answering retryable 500s.
#[test]
fn cancelled_stream_stops_retrying_and_wakes_from_backoff() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let connections = Arc::new(AtomicUsize::new(0));
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind failing server");
        let addr = listener.local_addr().expect("failing server addr");
        let counted = Arc::clone(&connections);
        std::thread::spawn(move || {
            for _ in 0..64 {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("set read timeout");
                let mut request = vec![0u8; 65536];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        let api_base = format!("http://{addr}/v1");

        let (tx, mut rx) = mpsc::channel(16);
        // Consume the first (pre-request) event, then drop the receiver
        // to cancel the turn while the first attempt is still in flight.
        tokio::spawn(async move {
            let _ = rx.recv().await;
        });

        let start = std::time::Instant::now();
        run_stream_with_retries(
            Client::new(),
            api_base,
            ProviderAuth::None {
                label: "test".to_string(),
            },
            false,
            "conv".to_string(),
            serde_json::json!({"model": "glm-5.3", "messages": [], "stream": true}),
            false, // Not Azure Responses.
            tx,
            Arc::new(Mutex::new(None)),
            "glm-5.3".to_string(),
            false, // Exercise chat-completions, not the Responses API.
            None,
        )
        .await;

        assert!(
            start.elapsed() < Duration::from_secs(5),
            "cancelled turn must not sit out the retry budget"
        );
        assert!(
            connections.load(Ordering::SeqCst) <= 1,
            "cancelled turn must not retry the request"
        );
    });
}

/// The exact error a local proxy relayed while its upstream was
/// deploying: a 200 SSE stream carrying `HTTP 503: {...DEPLOYING...}`.
const PROXY_DEPLOYING_503: &str = r#"HTTP 503: {"error":"We're deploying an update right now ⚙️ It only takes a few minutes and everything comes back on its own. Please try again shortly.","code":"DEPLOYING"}"#;

#[test]
fn in_stream_deploying_503_is_retryable_with_a_long_wait() {
    let lower = PROXY_DEPLOYING_503.to_lowercase();
    assert_eq!(parsed_http_status(&lower), Some(503));
    assert!(is_retryable_error(&lower));
    assert!(is_deploy_message(&lower));
    assert_eq!(DEPLOY_RETRY_WAIT, Duration::from_secs(30));
    assert!(DEPLOY_RETRY_WAIT <= jcode_provider_core::retry_after::MAX_RETRY_AFTER);
    // Wording alone, without a status, still retries.
    assert!(is_retryable_error(
        "we're deploying an update right now. please try again shortly."
    ));
    // An in-stream permanent failure keeps failing fast.
    assert!(!is_retryable_error(
        r#"http 401: {"error":"invalid api key"}"#
    ));
    // URLs never look like an `HTTP <code>` status.
    assert_eq!(
        parsed_http_status("endpoint: http://127.0.0.1:8317/v1 failed"),
        None
    );
}

/// The answer a provider streams once it is healthy again.
const HEALTHY_ANSWER_SSE: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"back online\"}}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n"
);

/// What the turn received from one `run_stream_with_retries` call.
struct RetryRun {
    /// Text deltas, with any rolled-back partial attempt discarded the way
    /// the agent discards it on `RetryRollback`.
    text: String,
    errors: Vec<String>,
    rollbacks: usize,
    connections: usize,
}

/// Serve `first_body` as a 200 SSE response to the first request and a
/// healthy answer to the second, then run the real retry loop against it.
fn run_with_failing_first_attempt(first_body: String) -> RetryRun {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let connections = Arc::new(AtomicUsize::new(0));
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().expect("test server addr");
        let counted = Arc::clone(&connections);
        std::thread::spawn(move || {
            for attempt in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("set read timeout");
                let mut request = vec![0u8; 65536];
                let _ = stream.read(&mut request);
                let body = if attempt == 0 {
                    first_body.clone()
                } else {
                    HEALTHY_ANSWER_SSE.to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });

        let (tx, mut rx) = mpsc::channel(64);
        let api_base = format!("http://{addr}/v1");
        let run = tokio::spawn(async move {
            run_stream_with_retries(
                Client::new(),
                api_base,
                ProviderAuth::None {
                    label: "test".to_string(),
                },
                false,
                "conv".to_string(),
                serde_json::json!({"model": "ntl/claude", "messages": [], "stream": true}),
                false, // Not Azure Responses.
                tx,
                Arc::new(Mutex::new(None)),
                "ntl/claude".to_string(),
                false, // Exercise chat-completions, not the Responses API.
                None,
            )
            .await;
        });

        let mut result = RetryRun {
            text: String::new(),
            errors: Vec::new(),
            rollbacks: 0,
            connections: 0,
        };
        while let Some(item) = rx.recv().await {
            match item {
                Ok(StreamEvent::TextDelta(delta)) => result.text.push_str(&delta),
                Ok(StreamEvent::RetryRollback { .. }) => {
                    result.rollbacks += 1;
                    result.text.clear();
                }
                Ok(StreamEvent::Error { message, .. }) => result.errors.push(message),
                Err(error) => result.errors.push(format!("{error:#}")),
                Ok(_) => {}
            }
        }
        run.await.expect("retry loop task");
        result.connections = connections.load(Ordering::SeqCst);
        result
    })
}

/// End to end: the first attempt gets a 200 stream whose only event is
/// the relayed deploy 503, the second gets a normal answer. The turn must
/// see the answer, not the error.
#[test]
fn in_stream_deploying_503_is_retried_until_the_provider_answers() {
    let run = run_with_failing_first_attempt(format!(
        "data: {}\n\ndata: [DONE]\n\n",
        serde_json::json!({"error": {"message": PROXY_DEPLOYING_503}})
    ));
    assert!(
        run.errors.is_empty(),
        "deploy 503 must not reach the turn: {:?}",
        run.errors
    );
    assert_eq!(run.text, "back online");
    assert_eq!(run.connections, 2, "one retry");
}

/// Openference ends a long stream with this error event when its own
/// upstream drops mid-response.
const INTERRUPTED_STREAM: &str = "The model provider's stream was interrupted. Please retry.";

#[test]
fn interrupted_stream_message_is_retryable() {
    let lower = INTERRUPTED_STREAM.to_lowercase();
    assert!(is_interrupted_stream_message(&lower));
    assert!(is_retryable_error(&lower));
    // The retry loop sees it wrapped in the attempt's error context.
    assert!(is_retryable_error(
        &format!(
            "openai-compatible stream error\n  endpoint: https://api.openference.com/v1/chat/completions\n  model: glm-5.3\n  auth: key\n  error: {INTERRUPTED_STREAM}"
        )
        .to_lowercase()
    ));
}

/// End to end: the provider streams part of an answer, then reports the
/// interruption. The partial attempt is rolled back and the request
/// resent, so the turn sees one clean answer and no error.
#[test]
fn interrupted_stream_mid_answer_is_rolled_back_and_retried() {
    let run = run_with_failing_first_attempt(format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        serde_json::json!({"choices": [{"delta": {"content": "half an ans"}}]}),
        serde_json::json!({"error": {"message": INTERRUPTED_STREAM}})
    ));
    assert!(
        run.errors.is_empty(),
        "an interrupted stream must not end the turn: {:?}",
        run.errors
    );
    assert_eq!(run.rollbacks, 1, "partial attempt rolled back");
    assert_eq!(run.text, "back online");
    assert_eq!(run.connections, 2, "one retry");
}
