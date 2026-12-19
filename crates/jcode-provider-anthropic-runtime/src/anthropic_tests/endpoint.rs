// Purpose: Set up isolated OAuth accounts, URL overrides and loopback responses for retry scenarios.
// Invariants: Restore environment values and discard endpoint overrides on scope exit.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/accounts.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/quota.rs
// └── crates/jcode-provider-anthropic-runtime/src/message_cases_1_tests.rs
use super::*;

pub(super) fn oauth_account(
    label: &str,
    access: &str,
    refresh: &str,
) -> jcode_base::auth::claude::AnthropicAccount {
    jcode_base::auth::claude::AnthropicAccount {
        record_id: None,
        label: label.to_string(),
        access: access.to_string(),
        refresh: refresh.to_string(),
        expires: chrono::Utc::now().timestamp_millis() + 8 * 60 * 60 * 1000,
        email: None,
        subscription_type: Some("max".to_string()),
        scopes: vec!["user:inference".to_string()],
    }
}

/// Tiny fake of the OAuth Messages endpoint. A bearer containing `LIMITED`
/// gets a subscription usage-limit 429 (`retry-after: 60`, unified reset
/// hours away); any other bearer gets a short streamed reply. Records each
/// request's bearer token.
pub(super) async fn spawn_fake_messages_api(
    reset_in_secs: u64,
) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_task = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let seen = Arc::clone(&seen_task);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                // Read headers, then the declared body.
                let (head_end, content_length) = loop {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                        let len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        break (pos + 4, len);
                    }
                };
                while buf.len() < head_end + content_length {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let token = head
                    .lines()
                    .find_map(|l| {
                        let lower = l.to_ascii_lowercase();
                        lower
                            .starts_with("authorization:")
                            .then(|| l["authorization:".len()..].trim().to_string())
                    })
                    .unwrap_or_default()
                    .trim_start_matches("Bearer ")
                    .to_string();
                let limited = token.contains("LIMITED");
                seen.lock().unwrap().push(token);
                let response = if limited {
                    let reset = chrono::Utc::now().timestamp() as u64 + reset_in_secs;
                    let body = r#"{"type":"error","error":{"type":"rate_limit_error","message":"This request would exceed your account's rate limit. Please try again later."}}"#;
                    format!(
                        "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nretry-after: {reset_in_secs}\r\nanthropic-ratelimit-unified-status: rejected\r\nanthropic-ratelimit-unified-reset: {reset}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    let body = concat!(
                        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":1,\"output_tokens\":0}}}\n\n",
                        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi from B\"}}\n\n",
                        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\n",
                        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                    );
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (format!("http://{addr}/v1/messages?beta=true"), seen)
}

pub(super) struct OAuthUrlOverride;

impl OAuthUrlOverride {
    pub(super) fn set(url: &str) -> Self {
        *OAUTH_API_URL_OVERRIDE.lock().unwrap() = Some(url.to_string());
        Self
    }
}

impl Drop for OAuthUrlOverride {
    fn drop(&mut self) {
        *OAUTH_API_URL_OVERRIDE.lock().unwrap() = None;
    }
}

fn minimal_oauth_request() -> ApiRequest {
    ApiRequest {
        model: "claude-opus-4-8".to_string(),
        max_tokens: 64,
        system: None,
        messages: Vec::new(),
        tools: None,
        metadata: None,
        thinking: None,
        output_config: None,
        temperature: None,
        service_tier: None,
        stream: true,
    }
}

/// Start `run_stream_with_retries` exactly as `complete()` does, on the
/// token currently stored.
pub(super) async fn start_oauth_stream(
    provider: &AnthropicProvider,
) -> mpsc::Receiver<Result<StreamEvent>> {
    let (token, is_oauth) = provider.get_access_token().await.unwrap();
    assert!(is_oauth);
    let (tx, rx) = mpsc::channel(100);
    tokio::spawn(run_stream_with_retries(
        provider.client.clone(),
        token,
        true,
        minimal_oauth_request(),
        tx,
        Arc::clone(&provider.credentials),
        provider.account_pin.clone(),
        "claude-opus-4-8".to_string(),
        provider.oauth_session_id.clone(),
        Arc::clone(&provider.model),
        provider.direct_transport.clone(),
        reasoning_request::RetrySettings::from_provider(provider),
    ));
    rx
}

/// Drain the stream until it ends. Returns (text, first error).
pub(super) async fn drain_stream(
    rx: &mut mpsc::Receiver<Result<StreamEvent>>,
) -> (String, Option<String>) {
    let mut text = String::new();
    while let Some(event) = rx.recv().await {
        match event {
            Ok(StreamEvent::TextDelta(delta)) => text.push_str(&delta),
            Ok(_) => {}
            Err(error) => return (text, Some(format!("{error:#}"))),
        }
    }
    (text, None)
}

pub(super) fn seed_two_pinnable_claude_accounts() -> (AccountPin, AccountPin) {
    let mut otter = oauth_account("claude-1", "token-otter", "refresh-otter");
    otter.email = Some("otter@example.com".to_string());
    let mut fox = oauth_account("claude-2", "token-fox", "refresh-fox");
    fox.email = Some("fox@example.com".to_string());
    let otter_label = jcode_base::auth::claude::upsert_account(otter).unwrap();
    let fox_label = jcode_base::auth::claude::upsert_account(fox).unwrap();
    jcode_base::auth::claude::set_active_account(&otter_label).unwrap();
    jcode_base::auth::claude::set_active_account_override(None);
    (
        jcode_base::auth::claude::pin_for_label(&otter_label).unwrap(),
        jcode_base::auth::claude::pin_for_label(&fox_label).unwrap(),
    )
}

pub(super) struct EnvVarGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    pub(super) fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_base::env::set_var(key, value);
        Self { key, previous }
    }

    pub(super) fn set_if_missing(key: &'static str, value: &str) -> Option<Self> {
        if jcode_env::var_os(key).is_some() {
            return None;
        }
        Some(Self::set(key, value))
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            jcode_base::env::set_var(self.key, previous);
        } else {
            jcode_base::env::remove_var(self.key);
        }
    }
}
