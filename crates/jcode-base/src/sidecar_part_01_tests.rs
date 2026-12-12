// Purpose: Preserve runtime regression items without growing the parent test module.

use super::*;
use crate::auth::codex;
use std::ffi::OsString;

#[tokio::test]
async fn openai_private_request_preserves_wire_body_headers_and_results() {
    use std::io::{Read, Write};
    use std::time::Duration;

    // Only loopback HTTP and explicit dummy auth, never credential discovery.
    for chatgpt in [false, true] {
        for success in [false, true] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!("http://{}/responses", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(std::time::Instant::now() < deadline, "request timed out");
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(err) => panic!("accept: {err}"),
                    }
                };
                // BSD/macOS accepted sockets can inherit the listener's mode.
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut received = Vec::new();
                let (header_end, length) = loop {
                    let mut chunk = [0; 4096];
                    let count = socket.read(&mut chunk).unwrap();
                    assert_ne!(count, 0);
                    received.extend_from_slice(&chunk[..count]);
                    if let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&received[..end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                let (key, value) = line.split_once(':')?;
                                key.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap();
                        break (end + 4, length);
                    }
                };
                while received.len() < header_end + length {
                    let mut chunk = [0; 4096];
                    let count = socket.read(&mut chunk).unwrap();
                    assert_ne!(count, 0);
                    received.extend_from_slice(&chunk[..count]);
                }
                let headers = String::from_utf8(received[..header_end].to_vec()).unwrap();
                assert!(headers.starts_with("POST /responses HTTP/1.1\r\n"));
                let headers: std::collections::HashMap<_, _> = headers
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .map(|(key, value)| (key.to_ascii_lowercase(), value.trim().to_owned()))
                    .collect();
                assert_eq!(
                    headers.get("authorization").map(String::as_str),
                    Some("Bearer test-only-token")
                );
                assert_eq!(
                    headers.get("content-type").map(String::as_str),
                    Some("application/json")
                );
                assert_eq!(
                    headers.get("originator").map(String::as_str),
                    chatgpt.then_some(OPENAI_ORIGINATOR)
                );
                assert_eq!(
                    headers.get("chatgpt-account-id").map(String::as_str),
                    chatgpt.then_some("test-account")
                );
                let body: serde_json::Value =
                    serde_json::from_slice(&received[header_end..header_end + length]).unwrap();
                assert_eq!(
                    body,
                    serde_json::json!({
                        "model": "test-model", "instructions": "system\n\"quoted\"",
                        "input": [{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hello λ"}]}],
                        "stream": chatgpt, "store": false, "reasoning": {"effort": "low"}
                    })
                );
                let (status, content_type, body) = if !success {
                    (
                        "403 Forbidden",
                        "application/json",
                        "{\"error\":\"test denial\"}",
                    )
                } else if chatgpt {
                    (
                        "200 OK",
                        "text/event-stream",
                        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\ndata: [DONE]\n\n",
                    )
                } else {
                    (
                        "200 OK",
                        "application/json",
                        "{\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"ok\"}]}]}",
                    )
                };
                write!(socket, "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            });
            let sidecar = Sidecar {
                client: reqwest::Client::builder()
                    .no_proxy()
                    .timeout(Duration::from_secs(10))
                    .build()
                    .unwrap(),
                model: "test-model".into(),
                max_tokens: 16,
                backend: SidecarBackend::OpenAI,
                provider: None,
                reasoning_override: None,
            };
            let result = sidecar
                .complete_openai_with_model(
                    &url,
                    "test-only-token",
                    Some("test-account"),
                    chatgpt,
                    "system\n\"quoted\"",
                    "hello λ",
                    "test-model",
                    Some("low"),
                )
                .await;
            server.join().unwrap();
            if success {
                assert_eq!(result.ok().expect("successful response"), "ok");
            } else {
                match result.unwrap_err() {
                    OpenAiSidecarError::Api { status, body } => {
                        assert_eq!(status, StatusCode::FORBIDDEN);
                        assert_eq!(body, "{\"error\":\"test denial\"}");
                    }
                    OpenAiSidecarError::Other(error) => panic!("unexpected error: {error}"),
                }
            }
        }
    }
}

#[test]
fn sidecar_model_metadata_never_infers_configured_identity() {
    assert_eq!(
        jcode_provider_core::nonempty_response_model(Some("served-snapshot")),
        Some("served-snapshot")
    );
    assert_eq!(
        jcode_provider_core::nonempty_response_model(Some(" served-snapshot ")),
        Some("served-snapshot")
    );
    for reported in [None, Some(""), Some("  ")] {
        assert_eq!(jcode_provider_core::nonempty_response_model(reported), None);
    }
    for (body, expected) in [
        (
            serde_json::json!({"model": " served-snapshot "}),
            Some("served-snapshot"),
        ),
        (serde_json::json!({"model": " "}), None),
        (serde_json::json!({"model": 42}), None),
        (serde_json::json!({}), None),
    ] {
        assert_eq!(openai_sidecar_response_model(Some(&body)), expected);
    }
    assert_eq!(openai_sidecar_response_model(None), None);
    let parsed: ClaudeMessagesResponse = serde_json::from_value(serde_json::json!({
        "model": "claude-served-snapshot", "content": []
    }))
    .unwrap();
    assert_eq!(parsed.model.as_deref(), Some("claude-served-snapshot"));
}

#[test]
fn parses_openai_responses_usage_with_cached_subset() {
    let usage = serde_json::json!({
        "input_tokens": 1200,
        "input_tokens_details": {"cached_tokens": 900},
        "output_tokens": 80,
        "total_tokens": 1280
    });
    let parsed = parse_openai_usage(&usage).expect("usage parsed");
    assert_eq!(parsed.input_tokens, 1200);
    assert_eq!(parsed.output_tokens, 80);
    assert_eq!(parsed.cache_read_input_tokens, Some(900));
    assert_eq!(parsed.cache_creation_input_tokens, None);
    assert!(parse_openai_usage(&serde_json::json!({})).is_none());
}

#[test]
fn sse_completed_event_exposes_response_usage() {
    let data = r#"{"type":"response.completed","response":{"model":"served-snapshot","usage":{"input_tokens":10,"output_tokens":3}}}"#;
    let event: SseEvent = serde_json::from_str(data).expect("sse event");
    assert_eq!(
        openai_sidecar_response_model(event.response.as_ref()),
        Some("served-snapshot")
    );
    let usage = event
        .response
        .as_ref()
        .and_then(|r| r.get("usage"))
        .and_then(parse_openai_usage)
        .expect("usage");
    assert_eq!(usage.input_tokens, 10);
    assert_eq!(usage.output_tokens, 3);
}

#[test]
fn claude_response_usage_includes_cache_buckets() {
    let body = r#"{"content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":5,"output_tokens":2,"cache_read_input_tokens":400,"cache_creation_input_tokens":30}}"#;
    let parsed: ClaudeMessagesResponse = serde_json::from_str(body).expect("claude response");
    let usage = parsed.usage.expect("usage");
    assert_eq!(usage.input_tokens, 5);
    assert_eq!(usage.output_tokens, 2);
    assert_eq!(usage.cache_read_input_tokens, Some(400));
    assert_eq!(usage.cache_creation_input_tokens, Some(30));
}

struct EnvVarGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    fn set_path(key: &'static str, value: &std::path::Path) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, previous }
    }

    fn unset(key: &'static str) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::remove_var(key);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            crate::env::set_var(self.key, previous);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

#[test]
fn test_sidecar_fast_model() {
    assert_eq!(SIDECAR_FAST_MODEL, "gpt-5.6-luna");
    assert_eq!(SIDECAR_CLAUDE_MODEL, "claude-haiku-4-5-20251001");
}

#[test]
fn sidecar_http_error_classifies_permanent_client_failures() {
    for status in [
        StatusCode::BAD_REQUEST,
        StatusCode::UNAUTHORIZED,
        StatusCode::FORBIDDEN,
        StatusCode::NOT_FOUND,
    ] {
        let error: anyhow::Error = SidecarHttpError {
            provider: "test",
            status,
            body: "failure".to_string(),
        }
        .into();
        assert_eq!(classify_error(&error), SidecarErrorKind::Permanent);
    }
}

#[test]
fn sidecar_http_error_classifies_retryable_failures() {
    for status in [StatusCode::TOO_MANY_REQUESTS, StatusCode::BAD_GATEWAY] {
        let error: anyhow::Error = SidecarHttpError {
            provider: "test",
            status,
            body: "failure".to_string(),
        }
        .into();
        assert_eq!(classify_error(&error), SidecarErrorKind::Transient);
    }
    assert_eq!(
        classify_error(&anyhow::anyhow!("connection reset")),
        SidecarErrorKind::Transient
    );
}

#[test]
fn test_backend_selection_prefers_openai() {
    // Make backend selection deterministic by isolating credentials.
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp jcode home");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _openai = EnvVarGuard::unset("OPENAI_API_KEY");

    codex::upsert_account_from_tokens("openai-1", "sk-test-key-123", "", None, None)
        .expect("write OpenAI test auth");
    crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: "claude-1".to_string(),
        access: "claude-access".to_string(),
        refresh: "claude-refresh".to_string(),
        expires: 4_102_444_800_000,
        email: None,
        scopes: Vec::new(),
        subscription_type: None,
    })
    .expect("write Claude test auth");

    let sidecar = Sidecar::with_configured_model(None);
    assert_eq!(sidecar.backend, SidecarBackend::OpenAI);
    assert_eq!(sidecar.model, SIDECAR_OPENAI_MODEL);
    codex::set_active_account_override(None);
    crate::auth::claude::set_active_account_override(None);
}

#[test]
fn test_chatgpt_oauth_uses_luna_with_no_reasoning_when_available() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp jcode home");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    codex::set_active_account_override(Some("openai-1".to_string()));
    crate::provider::clear_all_model_unavailability_for_account();
    crate::provider::populate_account_models(vec![
        SIDECAR_OPENAI_MODEL.to_string(),
        SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL.to_string(),
    ]);

    let (model, reasoning) = resolve_openai_request_model(SIDECAR_OPENAI_MODEL, true);
    assert_eq!(model, SIDECAR_OPENAI_MODEL);
    assert_eq!(reasoning, Some(SIDECAR_OPENAI_REASONING));

    codex::set_active_account_override(None);
}

#[test]
fn test_chatgpt_oauth_falls_back_to_gpt_5_4_low_when_luna_unavailable() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp jcode home");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    codex::set_active_account_override(Some("openai-1".to_string()));
    crate::provider::clear_all_model_unavailability_for_account();
    crate::provider::populate_account_models(vec![SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL.to_string()]);

    let (model, reasoning) = resolve_openai_request_model(SIDECAR_OPENAI_MODEL, true);
    assert_eq!(model, SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL);
    assert_eq!(reasoning, Some(SIDECAR_OPENAI_OAUTH_FALLBACK_REASONING));

    codex::set_active_account_override(None);
}

#[test]
fn test_build_openai_request_uses_configured_default_and_fallback_reasoning() {
    let request = build_openai_request(
        SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL,
        "system",
        "hello",
        true,
        Some(SIDECAR_OPENAI_OAUTH_FALLBACK_REASONING),
    );
    assert_eq!(request["model"], SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL);
    assert_eq!(
        request["reasoning"],
        serde_json::json!({"effort": SIDECAR_OPENAI_OAUTH_FALLBACK_REASONING})
    );

    let luna_request = build_openai_request(
        SIDECAR_OPENAI_MODEL,
        "system",
        "hello",
        true,
        Some(SIDECAR_OPENAI_REASONING),
    );
    assert_eq!(luna_request["model"], SIDECAR_OPENAI_MODEL);
    assert_eq!(
        luna_request["reasoning"],
        serde_json::json!({"effort": SIDECAR_OPENAI_REASONING})
    );
}

#[test]
fn test_openai_api_key_mode_uses_luna_with_no_reasoning() {
    let (model, reasoning) = resolve_openai_request_model(SIDECAR_OPENAI_MODEL, false);
    assert_eq!(model, SIDECAR_OPENAI_MODEL);
    assert_eq!(reasoning, Some(SIDECAR_OPENAI_REASONING));
}

// ---- Provider-backed sidecar (works on ALL providers) -------------------

/// Minimal provider stub that echoes a fixed reply for `complete`, so the
/// default `complete_simple` path the sidecar uses can be exercised without
/// network access. Stands in for any of the 8 real providers.
struct StubProvider {
    name: &'static str,
    reply: String,
}

#[async_trait::async_trait]
impl crate::provider::Provider for StubProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        let reply = self.reply.clone();
        let stream =
            futures::stream::once(
                async move { Ok(jcode_message_types::StreamEvent::TextDelta(reply)) },
            );
        Ok(Box::pin(stream))
    }

    fn name(&self) -> &str {
        self.name
    }

    fn model(&self) -> String {
        format!("{}-model", self.name)
    }

    fn fork(&self) -> std::sync::Arc<dyn crate::provider::Provider> {
        std::sync::Arc::new(StubProvider {
            name: self.name,
            reply: self.reply.clone(),
        })
    }
}

/// Stub that records the model it was switched to.
struct SwitchableProvider(std::sync::Mutex<String>);
