// Purpose: Exercise host isolation, discovery, bearer renewal, forks and parallel chat streaming against local fixtures.
// Invariants: Restore private home and configuration overrides and count usage only for valid stream endings.
// Outbound module/file tree:
// crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/copilot_usage.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Offline tests for Copilot runtime host capture, catalog lifecycle, and model choice.
//! Tests use loopback fixtures and a private JCODE_HOME.

use super::*;
use futures::StreamExt;
use std::io::{Read, Write};

fn serve(responses: Vec<(&'static str, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let worker = std::thread::spawn(move || {
        responses.into_iter().map(|(content_type, body)| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(std::time::Instant::now() < deadline, "Missing fixture request");
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(error) => panic!("Fixture accept failed: {error}"),
                }
            };
            // macOS hands accepted sockets the listener's non-blocking mode.
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut bytes = Vec::new();
            loop {
                let mut chunk = [0; 4096];
                let count = socket.read(&mut chunk).unwrap();
                assert!(count > 0);
                bytes.extend_from_slice(&chunk[..count]);
                if let Some(headers_end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..headers_end]);
                    let length = headers.lines().find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().unwrap())
                    }).unwrap_or(0);
                    if bytes.len() >= headers_end + 4 + length { break; }
                }
            }
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            String::from_utf8(bytes).unwrap()
        }).collect()
    });
    (base, worker)
}

struct HomeGuard {
    _directory: tempfile::TempDir,
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}
impl HomeGuard {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let keys = [
            "JCODE_COPILOT_MODEL",
            "JCODE_COPILOT_PREFETCH_STARTUP_GRACE_MS",
            "JCODE_HOME",
            "JCODE_GLOBAL_HOME",
            "COPILOT_GITHUB_TOKEN",
            "GH_TOKEN",
            "GITHUB_TOKEN",
        ];
        let previous = keys
            .into_iter()
            .map(|key| (key, jcode_env::var_os(key)))
            .collect();
        for key in keys {
            jcode_base::env::remove_var(key);
        }
        jcode_base::env::set_var("JCODE_HOME", directory.path());
        jcode_base::env::set_var("JCODE_GLOBAL_HOME", directory.path().join("global"));
        jcode_base::config::Config::invalidate_cache();
        jcode_base::auth::AuthStatus::invalidate_cache();
        Self {
            _directory: directory,
            previous,
        }
    }
}
impl Drop for HomeGuard {
    fn drop(&mut self) {
        for (key, value) in self.previous.drain(..) {
            match value {
                Some(value) => jcode_base::env::set_var(key, value),
                None => jcode_base::env::remove_var(key),
            }
        }
        jcode_base::config::Config::invalidate_cache();
        jcode_base::auth::AuthStatus::invalidate_cache();
    }
}

#[test]
fn captured_host_survives_reload_fork_refresh_and_future_model_requests() {
    let _lock = jcode_base::storage::lock_test_env();
    let _home = HomeGuard::new();
    let token =
        |value| json!({"token": value, "expires_at": Utc::now().timestamp() + 3600}).to_string();
    let model = |id| json!({"data":[{"id":id,"model_picker_enabled":true}]}).to_string();
    let (base, worker) = serve(vec![
        ("application/json", token("loopback-bearer-one")),
        ("application/json", model("arbitrary-future-2099")),
        ("application/json", model("arbitrary-future-2100")),
        ("application/json", "{\"unexpected\":[]}".into()),
        ("application/json", token("loopback-bearer-two")),
        ("text/event-stream", "data: {\"choices\":[{\"delta\":{\"content\":\"fixture answer\"}}]}\n\ndata: [DONE]\n\n".into()),
    ]);
    let mut endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("one.ghe.com")).unwrap();
    endpoints.api_base = base.clone();
    endpoints.token_url = format!("{base}/captured/token");
    let mut provider =
        CopilotApiProvider::new_with_endpoints("gho_loopback_fixture".into(), endpoints.clone());
    provider.client = reqwest::Client::builder().no_proxy().build().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        provider.refresh_model_catalog().await.unwrap();
        assert_eq!(
            provider.available_models_for_switching(),
            ["arbitrary-future-2099"]
        );
        assert_eq!(provider.model(), "arbitrary-future-2099");
        assert!(
            provider
                .model_routes()
                .iter()
                .any(|route| route.model == "arbitrary-future-2099")
        );
        provider.refresh_model_catalog().await.unwrap();
        assert_eq!(
            provider.available_models_display(),
            ["arbitrary-future-2100"]
        );
        assert!(provider.refresh_model_catalog().await.is_err());
        assert_eq!(
            provider.available_models_display(),
            ["arbitrary-future-2100"]
        );
        let cached =
            CopilotApiProvider::new_with_endpoints("unused_fixture".into(), endpoints.clone());
        assert_eq!(cached.available_models_display(), ["arbitrary-future-2100"]);
        let other = CopilotApiProvider::new_with_endpoints(
            "unused_fixture".into(),
            copilot_auth::CopilotEndpoints::from_enterprise_url(Some("two.ghe.com")).unwrap(),
        );
        assert!(
            !other
                .available_models_display()
                .contains(&"arbitrary-future-2100".into())
        );
        let mut config = jcode_base::config::Config::default();
        config.provider.copilot_enterprise_url = Some("two.ghe.com".into());
        config.save().unwrap();
        *provider.bearer_token.write().await = None;
        let fork = provider.fork();
        let mut stream = fork.complete(&[], &[], "fixture", None).await.unwrap();
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            events.push(event.unwrap());
        }
        assert!(!events.is_empty());
        assert_eq!(fork.model(), "arbitrary-future-2100");
    });
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 6);
    assert!(requests[0].starts_with("GET /captured/token "));
    for request in &requests[1..4] {
        assert!(request.starts_with("GET /models "));
    }
    assert!(requests[4].starts_with("GET /captured/token "));
    assert!(requests[5].starts_with("POST /chat/completions "));
    assert!(
        requests[5]
            .to_ascii_lowercase()
            .contains("authorization: bearer loopback-bearer-two")
    );
    assert!(requests[5].contains("arbitrary-future-2100"));
}

#[test]
fn auth_refresh_and_fork_keep_an_explicit_default_model_for_the_actual_request() {
    let _lock = jcode_base::storage::lock_test_env();
    let _home = HomeGuard::new();
    let catalog = json!({"data":[
        {"id":DEFAULT_MODEL,"model_picker_enabled":true},
        {"id":"claude-opus-4.6","model_picker_enabled":true}
    ]})
    .to_string();
    let (base,worker) = serve(vec![
        ("application/json",json!({"token":"loopback-manual-bearer","expires_at":Utc::now().timestamp()+3600}).to_string()),
        ("application/json",catalog.clone()),("application/json",catalog),
        ("text/event-stream","data: {\"choices\":[{\"delta\":{\"content\":\"manual-model-fixture\"}}]}\n\ndata: [DONE]\n\n".into()),
    ]);
    let mut endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("manual.ghe.com")).unwrap();
    endpoints.api_base = base.clone();
    endpoints.token_url = format!("{base}/token");
    let mut provider =
        CopilotApiProvider::new_with_endpoints("gho_manual_fixture".into(), endpoints);
    provider.client = reqwest::Client::builder().no_proxy().build().unwrap();
    provider.created_at = std::time::Instant::now() - std::time::Duration::from_secs(10);
    provider.set_model(DEFAULT_MODEL).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let after_prefetch = runtime.block_on(async {
        provider.prefetch_models().await.unwrap();
        let selected = provider.model();
        let fork = provider.fork();
        fork.refresh_model_catalog().await.unwrap();
        let mut stream = fork.complete(&[], &[], "fixture", None).await.unwrap();
        while let Some(event) = stream.next().await {
            event.unwrap();
        }
        selected
    });
    let requests = worker.join().unwrap();
    assert_eq!(
        after_prefetch, DEFAULT_MODEL,
        "auth catalog refresh replaced the explicit selection"
    );
    assert_eq!(provider.model(), DEFAULT_MODEL);
    assert!(
        requests[3].contains(&format!("\"model\":\"{DEFAULT_MODEL}\"")),
        "fork request must retain the selected model"
    );
}

#[test]
fn should_namespace_enterprise_catalog_cache_by_host() {
    let mut provider = super::tests::make_test_provider(Vec::new());
    provider.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("example.ghe.com")).unwrap();

    assert_eq!(
        provider.persisted_catalog_filename(),
        "copilot_models_cache.example.ghe.com.json"
    );
}

#[test]
fn should_isolate_catalog_caches_between_enterprise_hosts() {
    let mut first = super::tests::make_test_provider(Vec::new());
    first.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("first.ghe.com")).unwrap();
    let mut second = super::tests::make_test_provider(Vec::new());
    second.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("second.ghe.com")).unwrap();

    assert_ne!(
        first.persisted_catalog_filename(),
        second.persisted_catalog_filename()
    );
}

#[test]
fn should_share_catalog_cache_for_normalized_enterprise_host() {
    let mut first = super::tests::make_test_provider(Vec::new());
    first.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("example.ghe.com")).unwrap();
    let mut second = super::tests::make_test_provider(Vec::new());
    second.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("https://EXAMPLE.GHE.COM/"))
            .unwrap();

    assert_eq!(
        first.persisted_catalog_filename(),
        second.persisted_catalog_filename()
    );
}

#[test]
fn chat_completions_preserve_parallel_calls_and_only_record_valid_endings() {
    let _lock = jcode_base::storage::lock_test_env();
    let _home = HomeGuard::new();
    let provider = super::tests::make_test_provider(vec![]);
    let partial = "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n";
    let parallel = [
        json!({"choices":[{"delta":{"tool_calls":[
            {"index":0,"id":"a","function":{"name":"first"}},
            {"index":1,"id":"b","function":{"name":"second"}}
        ]}}]}),
        json!({"choices":[{"delta":{"tool_calls":[
            {"index":0,"function":{"arguments":"{\"a\":"}},
            {"index":1,"function":{"arguments":"{\"b\":"}}
        ]}}]}),
        json!({"choices":[{"delta":{"tool_calls":[
            {"index":1,"function":{"arguments":"2}"}},
            {"index":0,"id":"a","function":{"arguments":"1}"}}
        ]}}]}),
        json!({"choices":[{"finish_reason":"tool_calls"}]}),
        json!({"usage":{"prompt_tokens":7,"completion_tokens":3},"choices":[]}),
    ]
    .into_iter()
    .map(|chunk| format!("data: {chunk}\r\n\r\n"))
    .collect::<String>();
    let (base, worker) = serve(vec![
        (
            "text/event-stream",
            format!(
                "{partial}data: {{\"error\":{{\"message\":\"failed fixture\"}}}}\n\ndata: [DONE]\n\n"
            ),
        ),
        ("text/event-stream", partial.into()),
        (
            "text/event-stream",
            format!("{partial}event: error\ndata: named failure\n\ndata: [DONE]\n\n"),
        ),
        ("text/event-stream", format!("{parallel}data: [DONE]\n\n")),
        (
            "text/event-stream",
            "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}".into(),
        ),
    ]);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let before = jcode_base::copilot_usage::get_usage().all_time;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let replay = || async {
                let (tx, mut rx) = mpsc::channel(32);
                let response = client.get(&base).send().await.unwrap();
                let result = provider.process_sse_stream(response, tx, "gpt-4.1").await;
                let mut events = Vec::new();
                while let Some(event) = rx.recv().await {
                    events.push(event.unwrap());
                }
                (result, events)
            };
            for error in ["failed fixture", "premature EOF", "named failure"] {
                let (result, events) = replay().await;
                assert!(result.unwrap_err().to_string().contains(error));
                assert!(matches!(events.as_slice(), [StreamEvent::TextDelta(_)]));
                assert_eq!(
                    jcode_base::copilot_usage::get_usage().all_time.requests,
                    before.requests
                );
            }
            let (result, events) = replay().await;
            result.unwrap();
            assert_eq!(json!(events), json!([
                {"ToolUseStart":{"id":"a","name":"first"}},
                {"ToolInputDeltaFor":{"id":"a","delta":"{\"a\":"}},
                {"ToolUseStart":{"id":"b","name":"second"}},
                {"ToolInputDeltaFor":{"id":"b","delta":"{\"b\":"}},
                {"ToolInputDeltaFor":{"id":"b","delta":"2}"}},
                {"ToolInputDeltaFor":{"id":"a","delta":"1}"}},
                {"ToolUseEndFor":{"id":"a"}},
                {"ToolUseEndFor":{"id":"b"}},
                {"TokenUsage":{"input_tokens":7,"output_tokens":3,
                    "cache_read_input_tokens":null,"cache_creation_input_tokens":null}},
                {"MessageEnd":{"stop_reason":"tool_use"}}
            ]));
            let after = jcode_base::copilot_usage::get_usage().all_time;
            assert_eq!(after.requests, before.requests + 1);
            assert_eq!(after.input_tokens, before.input_tokens + 7);
            assert_eq!(after.output_tokens, before.output_tokens + 3);
            let (result, events) = replay().await;
            result.unwrap();
            assert!(
                matches!(events.as_slice(), [StreamEvent::MessageEnd { stop_reason: Some(s) }] if s == "end_turn")
            );
            assert_eq!(
                jcode_base::copilot_usage::get_usage().all_time.requests,
                before.requests + 2
            );
        });
    worker.join().unwrap();
}
