// Purpose: Check status parsing, overload and quota handling and local endpoint hints.
// Invariants: Permanent client failures stay fatal and transport failures retain actionable guidance.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/retry_policy.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// Stream a body that stays without events for longer than the idle budget.
fn run_with_quiet_start(quiet_frame: &'static [u8]) -> (Result<()>, String) {
    use std::io::{Read, Write};
    let _lock = crate::tests::ENV_LOCK.lock();
    let _idle = crate::tests::EnvVarGuard::set("JCODE_STREAM_IDLE_TIMEOUT_SECS", "1");
    jcode_base::config::invalidate_config_cache();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let api_base = format!("http://{}/v1", listener.local_addr().expect("addr"));
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut stream, _) = listener.accept()?;
        let _ = stream.read(&mut [0u8; 65536])?;
        stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )?;
        for _ in 0..6 {
            stream.write_all(quiet_frame)?;
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        stream.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
    });
    let run = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let (tx, mut rx) = mpsc::channel(64);
            let result = stream_response(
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
            .await;
            let mut text = String::new();
            while let Some(event) = rx.recv().await {
                if let Ok(StreamEvent::TextDelta(delta)) = event {
                    text.push_str(&delta);
                }
            }
            (result, text)
        });
    // The silent case closes the socket while the server is still writing.
    let _ = server.join().expect("server thread");
    run
}

#[test]
fn keepalive_comments_extend_the_idle_window() {
    let (result, text) = run_with_quiet_start(b": keepalive\n\n");
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(text, "done");
}

#[test]
fn a_silent_stream_still_times_out() {
    let (result, text) = run_with_quiet_start(b"");
    let error = format!("{:#}", result.expect_err("silence must end the attempt"));
    assert!(error.contains("no data received for 1 seconds"), "{error}");
    assert_eq!(text, "");
}

#[test]
fn local_endpoint_hint_mentions_ollama_actions() {
    let hint = local_endpoint_troubleshooting_hint("http://localhost:11434/v1", "llama3.2");
    assert!(hint.contains("ollama serve"));
    assert!(hint.contains("ollama pull"));
    assert!(hint.contains("--provider ollama"));
}

#[test]
fn local_endpoint_hint_mentions_lm_studio_server() {
    let hint = local_endpoint_troubleshooting_hint("http://127.0.0.1:1234/v1", "local-model");
    assert!(hint.contains("LM Studio"));
    assert!(hint.contains("Local Server"));
    assert!(hint.contains("/v1/models"));
}

/// #1596: an OpenAI-compatible provider answering 529 "heavy usage" (or
/// any other 5xx) must be retried, not fail the turn on the first try.
#[test]
fn every_5xx_status_including_529_is_retryable() {
    let body = r#"data: {"error":{"message":"We're experiencing heavy usage right now, please try again in a moment.","type":"server_error"}}"#;
    for status in [
        "500 internal server error",
        "502 bad gateway",
        "503 service unavailable",
        "520 <unknown status code>",
        "529 <unknown status code>",
    ] {
        let err = format!(
                "openai-compatible chat request failed\n  endpoint: https://compat.example.test/v1/chat/completions\n  model: glm-5.3\n  auth: compat_api_key\n  status: {status}\n  response: {body}"
            )
            .to_lowercase();
        assert!(is_retryable_error(&err), "{status} must be retried");
    }
}

#[test]
fn server_error_hint_points_at_provider_not_network() {
    let hint = http_status_hint(529, "https://compat.example.test/v1", "glm-5.3");
    assert!(hint.contains("overloaded"), "{hint}");
    assert!(!hint.contains("check network"), "{hint}");
}

#[test]
fn parsed_http_status_extracts_code() {
    assert_eq!(
        parsed_http_status("status: 402 payment required"),
        Some(402)
    );
    assert_eq!(parsed_http_status("  status:404 not found"), Some(404));
    assert_eq!(parsed_http_status("no status here"), None);
    // Embedded numbers elsewhere must not be misread as a status.
    assert_eq!(parsed_http_status("you requested 65536 tokens"), None);
}

#[test]
fn shared_status_adapter_ignores_metadata_before_permanent_failure() {
    let error =
        "endpoint: HTTP 529\nmodel: status: 503\nauth: HTTP 402\nHTTP 401: temporarily unavailable";
    assert!(!is_retryable_error(error));
}

#[test]
fn chinese_gateway_unavailable_event_is_retried() {
    assert!(is_retryable_error(
        "服务暂时不可用。 原因：上游服务、网络链路或代理返回异常响应。 解决方案：请稍后重试。"
    ));
}

#[test]
fn shared_status_adapter_retries_relayed_529() {
    assert!(is_retryable_error("HTTP 529: upstream busy"));
}

#[test]
fn payment_required_is_not_retryable() {
    let err = "openai-compatible chat request failed\n  endpoint: \
            https://openrouter.ai/api/v1/chat/completions\n  model: openai/gpt-5.4\n  \
            auth: openrouter_api_key\n  status: 402 payment required\n  response: \
            {\"error\":{\"message\":\"this request requires more credits, or fewer \
            max_tokens. you requested up to 65536 tokens, but can only afford 34424\"}}";
    assert!(!is_retryable_error(err));
}

/// Field report: OpenCode Zen free models answer 429 FreeUsageLimitError.
/// That was retried 8 times with backoff, so `jcode run` printed nothing.
#[test]
fn exhausted_quota_429_fails_fast_but_rate_limit_429_retries() {
    let quota = "openai-compatible chat request failed\n  status: 429 Too Many Requests\n  response: {\"type\":\"error\",\"error\":{\"type\":\"FreeUsageLimitError\",\"message\":\"Free usage limit reached.\"}}"
            .to_lowercase();
    assert!(!is_retryable_error(&quota));
    let openai =
        "status: 429 too many requests\n  response: {\"error\":{\"code\":\"insufficient_quota\"}}";
    assert!(!is_retryable_error(openai));
    let rate = "status: 429 too many requests\n  response: {\"error\":{\"message\":\"rate limit exceeded, retry in 2s\"}}";
    assert!(is_retryable_error(rate));
}

#[test]
fn client_errors_are_not_retryable() {
    for status in [400u16, 401, 402, 403, 404, 405, 406, 422] {
        let err = format!("chat request failed\n  status: {status} client error");
        assert!(
            !is_retryable_error(&err),
            "status {status} should not be retryable"
        );
    }
}

#[test]
fn server_errors_remain_retryable() {
    assert!(is_retryable_error(
        "chat request failed\n  status: 503 service unavailable"
    ));
    assert!(is_retryable_error(
        "chat request failed\n  status: 500 internal server error"
    ));
    // Provider overload messages should still be retried.
    assert!(is_retryable_error("overloaded"));
}

#[test]
fn http_429_is_retryable_without_rate_limit_words_in_body() {
    assert!(is_retryable_error(
        "chat request failed\n  status: 429 unknown\n  response: {}"
    ));
}

/// Openference DNS failures reach the retry classifier as the full
/// context + cause chain (`{:#}`, then lowercased by the loop). The
/// shared transport classifier already knows these connect-phase faults;
/// these regressions lock the exact real-world resolver wordings (macOS
/// and Linux getaddrinfo, plus the temporary-resolution failure some
/// resolvers report) so a connect-phase DNS fault never surfaces as a
/// failed turn instead of a retry.
#[test]
fn dns_connect_chain_is_retryable_across_platform_wordings() {
    let chains = [
        // reqwest 0.12 + hyper-util on macOS
        "Failed to send OpenAI-compatible chat request\n  endpoint: https://api.openference.com/v1/chat/completions\n  model: glm-5.3\n  auth: api key\nHint: check network connectivity, DNS/TLS, that the base URL includes the API version (usually /v1), and that the model exists on the provider.: error sending request for url (https://api.openference.com/v1/chat/completions): client error (Connect): dns error: failed to lookup address information: nodename nor servname provided, or not known",
        // Linux glibc resolver wording
        "Failed to send OpenAI-compatible chat request\n  endpoint: https://api.openference.com/v1/chat/completions\n  model: glm-5.3\n  auth: api key\nHint: check network connectivity, DNS/TLS, that the base URL includes the API version (usually /v1), and that the model exists on the provider.: error sending request for url (https://api.openference.com/v1/chat/completions): client error (Connect): dns error: failed to lookup address information: Name or service not known",
        // Some resolvers report it as a temporary failure instead
        "error sending request for url (https://api.openference.com/v1/chat/completions): error trying to connect: dns error: temporary failure in name resolution",
    ];
    for chain in &chains {
        assert!(
            is_retryable_error(&chain.to_lowercase()),
            "DNS connect-phase chain must be retried: {chain}"
        );
    }
}

/// Openference answered a busy period with a 529 and a server_error body
/// ("heavy usage ... please try again in a moment"). That is temporary:
/// it must be retried, not reported as a failed turn at once.
#[test]
fn provider_overload_529_is_retryable() {
    let err = "openai-compatible chat request failed\n  endpoint: \
            https://api.openference.com/v1/chat/completions\n  model: glm-5.3\n  \
            status: 529 <unknown status code>\n  response: data: {\"error\":{\"message\":\
            \"we're experiencing heavy usage right now, which may cause increased latency \
            or temporary unavailability. we're working on adding more capacity, please try \
            again in a moment.\",\"type\":\"server_error\"}}data: [done]";
    assert!(is_retryable_error(err));
    for status in [500u16, 501, 502, 503, 504, 520, 529, 599] {
        let err = format!("chat request failed\n  status: {status} whatever\n  response: {{}}");
        assert!(is_retryable_error(&err), "status {status} should retry");
    }
    // The same wording inside a stream error (no HTTP status) retries too.
    assert!(is_retryable_error(
        "openai-compatible stream error\n  error: we're experiencing heavy usage right now"
    ));
    // Hint names the provider, not the network.
    let hint = http_status_hint(529, "https://api.openference.com/v1", "glm-5.3");
    assert!(hint.contains("overloaded"), "{hint}");
    assert!(!hint.contains("network connectivity"), "{hint}");
}

/// Openference answers an outage of its own upstream with a 429. The
/// hint must name the outage, not tell the user they hit a rate limit.
#[test]
fn unavailable_429_gets_the_outage_hint_not_the_rate_limit_hint() {
    let api = "https://api.openference.com/v1";
    let outage = r#"data: {"error":{"message":"The model provider is temporarily unavailable. Please try again in a moment.","type":"server_error"}}data: [DONE]"#;
    let hint = response_hint(429, outage, api, "glm-5.3");
    assert!(hint.contains("temporary server problem"), "{hint}");
    assert!(!hint.contains("rate limited"), "{hint}");
    // Through a local proxy (127.0.0.1:8317) it is the same outage, not
    // a local server that is down.
    let via_proxy = response_hint(429, outage, "http://127.0.0.1:8317/v1", "glm-5.3");
    assert_eq!(via_proxy, PROVIDER_OUTAGE_HINT);
    // A real rate limit keeps the rate-limit hint.
    let limited = r#"{"error":"Rate limit exceeded. Too many requests per minute."}"#;
    let rate_limit_hint = http_status_hint(429, api, "glm-5.3");
    assert_eq!(response_hint(429, limited, api, "glm-5.3"), rate_limit_hint);
    assert_eq!(response_hint(429, "", api, "glm-5.3"), rate_limit_hint);
}

/// A 402 means the server answered: the hint must name the billing limit,
/// not send the user to check their network.
#[test]
fn status_hint_names_billing_for_402_not_network() {
    let hint = http_status_hint(402, "https://apiduck.servepics.com/v1", "glm-5.3");
    assert!(hint.contains("billing limit"), "{hint}");
    assert!(hint.contains("/model"), "{hint}");
    assert!(!hint.contains("network connectivity"), "{hint}");

    assert!(http_status_hint(401, "https://api.example.com/v1", "m").contains("API key"));
    assert!(http_status_hint(404, "https://api.example.com/v1", "m").contains("/v1"));
    // Local servers keep their own advice (e.g. `ollama pull` for a 404).
    assert!(http_status_hint(404, "http://localhost:11434/v1", "llama3.2").contains("ollama pull"));
    // Server errors keep the endpoint-specific advice.
    assert!(
        http_status_hint(503, "http://localhost:11434/v1", "llama3.2").contains("ollama serve")
    );
}

#[test]
fn forbidden_hint_distinguishes_content_policy_from_access_denial() {
    let api = "https://api.example.com/v1";
    let body = r#"{"error":{"type":"content_policy_violation","message":"Rejected"}}"#;
    let hint = response_hint(403, body, api, "m");
    assert!(hint.contains("content policy"), "{hint}");
    assert!(!hint.contains("API key"), "{hint}");
    let denied = response_hint(403, "Forbidden", api, "m");
    assert!(denied.contains("access"), "{denied}");
    assert!(!denied.contains("rejected the API key"), "{denied}");
}
