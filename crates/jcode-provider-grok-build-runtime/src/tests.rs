// Purpose: Exercise catalog refresh, stable routes, served-model events and unauthorized stream recovery.
// Invariants: Preserve cached discovery after failure and never replay a turn after output or a second rejection.
// Outbound module/file tree:
// crates/jcode-provider-grok-build-runtime/src/tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-grok-build-runtime/src/lib.rs
// ├── crates/jcode-provider-grok-build-runtime/src/tests/chat_proxy.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// └── external: tokio [test]
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn live_catalog_reaches_grok_picker_and_force_refresh_preserves_cache_on_failure() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for (status, body) in [
            (
                "200 OK",
                r#"{"data":[{"model":"grok-4.7","context_window":700000}]}"#,
            ),
            (
                "200 OK",
                r#"{"data":[{"model":"grok-future-release","context_window":900000}]}"#,
            ),
            ("503 Service Unavailable", r#"{"error":"temporary outage"}"#),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 8192];
            let count = stream.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..count]).starts_with("GET /v1/models "));
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    // Inject only the HTTP transport. Exercise the real wrapper's discovery,
    // switching, route publication and refresh methods without credentials.
    let profile = jcode_base::config::NamedProviderConfig {
        base_url: format!("http://{address}/v1"),
        auth: jcode_base::config::NamedProviderAuth::None,
        model_catalog: true,
        default_model: Some("grok-4.6".into()),
        ..Default::default()
    };
    let provider = GrokBuildProvider {
        inner: Arc::new(
            OpenRouterProvider::new_named_openai_compatible(
                &format!(
                    "grok-discovery-test-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ),
                &profile,
            )
            .unwrap(),
        ),
    };
    provider.prefetch_models().await.unwrap();
    assert!(
        provider
            .available_models_for_switching()
            .contains(&"grok-4.7".into())
    );
    assert!(
        provider
            .model_routes()
            .iter()
            .any(|route| route.model == "grok-4.7" && route.api_method == ROUTE_API_METHOD)
    );
    provider.set_model("grok-build:grok-4.7").unwrap();
    assert_eq!(provider.context_window(), 700_000);

    // A release not known to this binary must be discovered even while the
    // existing cache is fresh. Never turn this into a static allowlist test.
    provider.refresh_model_catalog().await.unwrap();
    assert!(
        provider
            .available_models_for_switching()
            .contains(&"grok-future-release".into())
    );
    assert!(provider.refresh_model_catalog().await.is_err());
    assert!(
        provider
            .available_models_for_switching()
            .contains(&"grok-future-release".into())
    );
    server.join().unwrap();
}

#[test]
fn model_selection_strips_route_prefix_and_rejects_empty() {
    let provider = GrokBuildProvider::new();
    assert_eq!(provider.model(), default_model());
    provider.set_model("grok-build:grok-4.5").unwrap();
    assert_eq!(provider.model(), "grok-4.5");
    provider.set_model("grok-code-fast-1").unwrap();
    assert_eq!(provider.model(), "grok-code-fast-1");
    assert!(provider.set_model("grok-build:").is_err());
    assert!(provider.set_model("  ").is_err());
    assert_eq!(
        GrokBuildProvider::with_model("grok-build:grok-4.5").model(),
        "grok-4.5"
    );
}

#[test]
fn routes_keep_stable_ids_and_jcode_owns_tools() {
    let provider = GrokBuildProvider::new();
    let routes = provider.model_routes();
    assert!(routes.iter().any(|route| route.model == "grok-4.6"));
    assert!(
        routes
            .iter()
            .all(|route| route.api_method == ROUTE_API_METHOD)
    );
    assert_eq!(
        jcode_provider_core::ModelRouteApiMethod::parse(ROUTE_API_METHOD),
        jcode_provider_core::ModelRouteApiMethod::GrokBuild
    );
    assert!(!provider.handles_tools_internally());
    assert!(provider.supports_compaction());
    assert_eq!(provider.name(), "grok-build");
    assert_eq!(provider.context_window(), 500_000);
    let fork = provider.fork();
    assert_eq!(fork.model(), provider.model());
}

mod chat_proxy;

#[test]
fn classifies_proxy_401_messages() {
    assert!(is_unauthorized_text(
        "OpenAI-compatible chat request failed\n  status: 401 Unauthorized\n  response: {}"
    ));
    assert!(is_unauthorized_text(
        "HTTP 401: Invalid or expired credentials (auth_kind=bearer, x_xai_token_auth=xai-grok-cli)"
    ));
    assert!(!is_unauthorized_text("status: 429 Too Many Requests"));
    assert!(!is_unauthorized_text("processed 401 tokens"));
}

fn stream_of(items: Vec<Result<StreamEvent>>) -> EventStream {
    Box::pin(futures::stream::iter(items))
}

#[tokio::test]
async fn resolved_model_is_forwarded_without_request_inference() {
    let stream = AuthRetryStream {
        inner: stream_of(vec![
            Ok(StreamEvent::ResolvedModel {
                model: "grok-actual-upstream".into(),
            }),
            Ok(StreamEvent::TextDelta("hello".into())),
        ]),
        retry: None,
        pending: None,
        saw_output: false,
    };
    let items: Vec<_> = stream.collect().await;
    assert!(matches!(&items[0], Ok(StreamEvent::ResolvedModel { model })
        if model == "grok-actual-upstream"));
    let stream = AuthRetryStream {
        inner: stream_of(vec![Ok(StreamEvent::TextDelta("hello".into()))]),
        retry: None,
        pending: None,
        saw_output: false,
    };
    let items: Vec<_> = stream.collect().await;
    assert!(
        !items
            .iter()
            .any(|item| matches!(item, Ok(StreamEvent::ResolvedModel { .. })))
    );
}

#[tokio::test]
async fn retries_once_on_401_before_output() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let stream = AuthRetryStream {
        inner: stream_of(vec![Err(anyhow::anyhow!("status: 401 Unauthorized"))]),
        retry: Some(Box::new(move || -> RetryFuture {
            counter.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(stream_of(vec![Ok(StreamEvent::TextDelta("hi".into()))])) })
        })),
        pending: None,
        saw_output: false,
    };
    let items: Vec<_> = stream.collect().await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(items.len(), 1);
    assert!(matches!(&items[0], Ok(StreamEvent::TextDelta(text)) if text == "hi"));
}

#[tokio::test]
async fn does_not_retry_after_output_or_twice() {
    let stream = AuthRetryStream {
        inner: stream_of(vec![
            Ok(StreamEvent::TextDelta("partial".into())),
            Err(anyhow::anyhow!("status: 401 Unauthorized")),
        ]),
        retry: Some(Box::new(|| -> RetryFuture { panic!("must not retry") })),
        pending: None,
        saw_output: false,
    };
    let items: Vec<_> = stream.collect().await;
    assert_eq!(items.len(), 2);
    assert!(items[1].is_err());

    let stream = AuthRetryStream {
        inner: stream_of(vec![Err(anyhow::anyhow!("status: 401 Unauthorized"))]),
        retry: Some(Box::new(|| -> RetryFuture {
            Box::pin(async { Ok(stream_of(vec![Err(anyhow::anyhow!("status: 401 again"))])) })
        })),
        pending: None,
        saw_output: false,
    };
    let items: Vec<_> = stream.collect().await;
    assert_eq!(items.len(), 1);
    assert!(items[0].is_err());
}
