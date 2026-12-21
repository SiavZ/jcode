// Purpose: Capture host-specific session headers, prompt cache keys and Grok subscription requests.
// Invariants: Keep conversation identifiers stable per session and restrict headers to their intended hosts.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_wire.rs
//! Wire-level request tests: per-host headers, reasoning effort, Grok Build.

use super::*;

/// Issue #1167: OpenCode Go/Zen require a stable per-conversation
/// `x-opencode-session` header; other OpenAI-compatible hosts must not get it.
#[test]
fn opencode_session_header_only_for_opencode_hosts() {
    assert!(is_opencode_api_base("https://opencode.ai/zen/go/v1"));
    assert!(is_opencode_api_base("https://opencode.ai/zen/v1"));
    assert!(is_opencode_api_base("https://api.opencode.ai/v1"));
    assert!(!is_opencode_api_base("https://openrouter.ai/api/v1"));
    assert!(!is_opencode_api_base("https://api.deepseek.com/v1"));
    assert!(!is_opencode_api_base("not a url"));

    let client = reqwest::Client::new();
    let req = apply_opencode_session_header(
        client.post("https://opencode.ai/zen/go/v1/chat/completions"),
        "https://opencode.ai/zen/go/v1",
        "conv-123",
    )
    .build()
    .unwrap();
    assert_eq!(
        req.headers()
            .get(OPENCODE_SESSION_HEADER)
            .and_then(|v| v.to_str().ok()),
        Some("conv-123")
    );

    let req = apply_opencode_session_header(
        client.post("https://openrouter.ai/api/v1/chat/completions"),
        "https://openrouter.ai/api/v1",
        "conv-123",
    )
    .build()
    .unwrap();
    assert!(req.headers().get(OPENCODE_SESSION_HEADER).is_none());
}

#[test]
fn opencode_session_ids_are_uuids_and_unique() {
    let a = new_conversation_id();
    let b = new_conversation_id();
    assert_ne!(a, b);
    assert!(uuid::Uuid::parse_str(&a).is_ok());
}

#[test]
fn a6api_cache_key_hosts_are_scoped() {
    for url in [
        "https://a6api.com/v1",
        "https://api.a6api.com/v1",
        "https://api.a6api.vip/v1",
        "https://cf.a6api.net/v1",
    ] {
        assert!(is_a6api_api_base(url), "{url}");
    }
    for url in [
        "https://compat.example.test/v1",
        "https://nota6api.com/v1",
        "https://a6api.com.example.test/v1",
        "https://example.test/a6api.com",
        "not a url",
    ] {
        assert!(!is_a6api_api_base(url), "{url}");
    }
}

#[test]
fn a6api_cache_key_on_wire_survives_resume_and_respects_fork_and_override() {
    for (host, session_id, fork, override_key) in [
        ("api.a6api.com", None, false, None),
        ("api.a6api.com", Some("session-resumed"), false, None),
        ("api.a6api.com", Some("session-resumed"), false, None),
        ("api.a6api.com", None, true, None),
        ("api.a6api.com", Some("session-child"), true, None),
        (
            "api.a6api.com",
            Some("session-resumed"),
            false,
            Some("custom-key"),
        ),
        ("compat.example.test", Some("session-resumed"), false, None),
    ] {
        let (addr, captured) = spawn_header_capturing_server();
        let provider = OpenRouterProvider {
            client: reqwest::Client::builder()
                .no_proxy()
                .resolve(host, addr)
                .build()
                .unwrap(),
            api_base: format!("http://{host}:{}/v1", addr.port()),
            supports_model_catalog: false,
            extra_body: override_key
                .map(|key| serde_json::Map::from_iter([("prompt_cache_key".into(), key.into())])),
            ..make_custom_compatible_provider()
        };
        let fallback_key = provider.conversation_id.clone();
        let active: Arc<dyn Provider> = if fork {
            provider.set_session_id("session-parent");
            provider.fork()
        } else {
            Arc::new(provider)
        };
        if let Some(session_id) = session_id {
            active.set_session_id(session_id);
        }
        active.set_session_id("");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut stream = active
                .complete(&[], &[], "cache fixture", None)
                .await
                .unwrap();
            while let Some(event) = stream.next().await {
                event.unwrap();
            }
        });
        let raw = captured.recv_timeout(Duration::from_secs(5)).unwrap();
        let body = parse_captured_request_body(&raw);
        if host != "api.a6api.com" {
            assert!(body.get("prompt_cache_key").is_none());
        } else if let Some(key) = override_key.or(session_id) {
            assert_eq!(body["prompt_cache_key"], key);
        } else if fork {
            let key = body["prompt_cache_key"].as_str().unwrap();
            assert_ne!(key, fallback_key);
            assert_ne!(key, "session-parent");
            assert!(uuid::Uuid::parse_str(key).is_ok());
        } else {
            assert_eq!(body["prompt_cache_key"], fallback_key);
        }
    }
}

/// Wire-level check for issue #1167: a real `chat/completions` request whose
/// api_base host is `opencode.ai` carries `x-opencode-session`, and a
/// request to another host does not. The DNS override points the hostname at
/// a local listener, so the full stream path (including retries) is exercised.
fn spawn_header_capturing_server() -> (std::net::SocketAddr, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        loop {
            let (mut stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("read timeout");
            let mut buf = vec![0u8; 65536];
            let n = stream.read(&mut buf).unwrap_or(0);
            // Chat preflight may fetch model/pricing metadata. Return the actual
            // Grok catalog shape rather than treating GET /models as an SSE chat.
            if String::from_utf8_lossy(&buf[..n]).starts_with("GET /v1/models ") {
                let body = r#"{"data":[{"model":"grok-4.6","context_window":500000}]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                continue;
            }
            let _ = tx.send(String::from_utf8_lossy(&buf[..n]).to_string());
            let body = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            break;
        }
    });
    (addr, rx)
}

fn captured_request_for_host(host: &str, conversation_id: &str) -> String {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let (addr, rx) = spawn_header_capturing_server();
        let client = reqwest::Client::builder()
            .resolve(host, addr)
            .build()
            .expect("client");
        let api_base = format!("http://{host}:{}/zen/go/v1", addr.port());
        let (tx, mut events) = tokio::sync::mpsc::channel::<anyhow::Result<StreamEvent>>(64);
        super::openrouter_sse_stream::run_stream_with_retries(
            client,
            api_base,
            ProviderAuth::None {
                label: "test".to_string(),
            },
            false,
            conversation_id.to_string(),
            serde_json::json!({"model": "m", "messages": [], "stream": true}),
            false,
            tx,
            Arc::new(Mutex::new(None)),
            "m".to_string(),
            false,
            None,
        )
        .await;
        while events.recv().await.is_some() {}
        rx.recv_timeout(Duration::from_secs(5))
            .expect("server captured request")
    })
}

#[test]
fn opencode_session_header_is_sent_on_the_wire_only_to_opencode_hosts() {
    let raw = captured_request_for_host("opencode.ai", "conv-wire-1167").to_ascii_lowercase();
    assert!(
        raw.contains("x-opencode-session: conv-wire-1167"),
        "opencode.ai request lacked the header:\n{raw}"
    );

    let raw = captured_request_for_host("example.test", "conv-wire-1167").to_ascii_lowercase();
    assert!(
        !raw.contains("x-opencode-session"),
        "non-opencode host received the header:\n{raw}"
    );
}

/// Grok Build: a real chat/completions request built by the Grok Build
/// subscription runtime carries the OIDC bearer from `$GROK_HOME/auth.json`
/// and the Grok CLI identity headers the chat proxy requires, plus Jcode's
/// tools in OpenAI format (Jcode owns tool execution).
#[test]
fn grok_build_subscription_request_spoofs_grok_cli_and_uses_oidc_bearer() {
    let _lock = ENV_LOCK.lock();
    let grok_home = TempDir::new().expect("grok home");
    std::fs::write(
        grok_home.path().join("auth.json"),
        format!(
            r#"{{"https://auth.x.ai::{}": {{"key":"oidc-access","auth_mode":"oidc","expires_at":"2999-01-01T00:00:00Z"}}}}"#,
            jcode_base::auth::grok_build::OAUTH_CLIENT_ID
        ),
    )
    .expect("auth.json");
    let _home = EnvVarGuard::set("GROK_HOME", grok_home.path());
    let _deploy = EnvVarGuard::remove("GROK_DEPLOYMENT_KEY");
    let _version = EnvVarGuard::set("JCODE_GROK_CLI_VERSION", "9.8.7");
    let (addr, rx) = spawn_header_capturing_server();
    let _base = EnvVarGuard::set(
        "GROK_CLI_CHAT_PROXY_BASE_URL",
        format!("http://127.0.0.1:{}/v1", addr.port()),
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let raw = rt.block_on(async {
        let provider = OpenRouterProvider::new_grok_build_subscription("grok-4.6");
        assert_eq!(provider.context_window(), 500_000);
        let tools = vec![ToolDefinition {
            name: "bash".to_string(),
            description: "run".to_string(),
            input_schema: serde_json::json!({"type":"object","properties":{"cmd":{"type":"string"}}}),
            defer_loading: false,
        }];
        let mut stream = provider
            .complete(&[Message::user("hello")], &tools, "sys", None)
            .await
            .expect("stream");
        while stream.next().await.is_some() {}
        rx.recv_timeout(Duration::from_secs(5))
            .expect("server captured request")
    });
    let lower = raw.to_ascii_lowercase();
    assert!(lower.starts_with("post /v1/chat/completions "), "{raw}");
    for expected in [
        "authorization: bearer oidc-access",
        "user-agent: grok-cli/9.8.7",
        "x-xai-token-auth: xai-grok-cli",
        "x-grok-client-version: 9.8.7",
        "x-grok-client-identifier: grok-shell",
        "x-grok-client-surface: cli",
        "x-grok-model-override: grok-4.6",
        "x-grok-conv-id: ",
        "x-grok-req-id: ",
    ] {
        assert!(lower.contains(expected), "missing `{expected}` in:\n{raw}");
    }
    assert!(!lower.contains("user-agent: jcode"), "{raw}");
    assert!(!lower.contains("http-referer"), "{raw}");
    let body: serde_json::Value =
        serde_json::from_str(raw.split("\r\n\r\n").nth(1).expect("body")).expect("json body");
    assert_eq!(body["model"], "grok-4.6");
    assert_eq!(body["stream"], true);
    assert_eq!(body["tools"][0]["function"]["name"], "bash");
    assert_eq!(body["messages"][0]["role"], "system");
    assert!(body.get("reasoning_effort").is_none());
}

#[path = "openrouter_tests/azure_wire.rs"]
mod azure_wire;
#[path = "openrouter_tests/reasoning_wire.rs"]
mod reasoning_wire;
