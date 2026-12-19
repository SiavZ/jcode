// Purpose: Drive competing account and model routes through a local Messages responder.
// Invariants: Capture actual bearer and model selection and bound the wait for each retry.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/account_failover_tests/wire.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_failover_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: reqwest [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use jcode_message_types::ConnectionPhase;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn exercise_http(
    account_labels: Vec<String>,
    response: &str,
    router_case: Option<RouterCase>,
) -> (RetryDecision, usize, bool) {
    let through_router = router_case.is_some();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/v1/messages?beta=true",
        listener.local_addr().unwrap()
    );
    let requests = Arc::new(AtomicUsize::new(0));
    let server_requests = requests.clone();
    let response = response.to_owned();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        // Cached rejection must never send a request for the first account.
        let first_attempt =
            usize::from(router_case.is_some_and(|case| case.cached_first_rejection));
        for attempt in first_attempt..if through_router { 2 } else { 1 } {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let (mut socket, _) = loop {
                match listener.accept() {
                    Ok(connection) => break connection,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "expected HTTP account request did not arrive"
                        );
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(error) => panic!("local HTTP accept failed: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            loop {
                let mut buffer = [0; 4096];
                let count = socket.read(&mut buffer).unwrap();
                assert!(count > 0, "request ended before complete body");
                request.extend_from_slice(&buffer[..count]);
                if let Some(header_end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n")
                {
                    let headers = String::from_utf8_lossy(&request[..header_end]);
                    let content_length: usize = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse().unwrap())
                        })
                        .unwrap();
                    if request.len() >= header_end + 4 + content_length {
                        let expected_token = if through_router {
                            if attempt == 0 {
                                "access-first"
                            } else {
                                "access-second"
                            }
                        } else {
                            "access-first"
                        };
                        assert!(
                            headers
                                .to_ascii_lowercase()
                                .contains(&format!("authorization: bearer {expected_token}"))
                        );
                        break;
                    }
                }
            }
            server_requests.fetch_add(1, Ordering::SeqCst);
            if attempt == 0 || router_case.is_some_and(|case| case.exhaust_alternate) {
                socket.write_all(response.as_bytes()).unwrap();
            } else {
                let body = concat!(
                    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":1}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                );
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        }
    });

    // Construct outside the runtime, avoiding unrelated background usage HTTP.
    let mut provider = AnthropicProvider::new();
    provider.client = Client::builder().no_proxy().build().unwrap();
    provider.direct_transport.oauth_api_url = Some(endpoint.clone());
    provider.oauth_preflight_done.store(true, Ordering::Relaxed);
    let retry_settings = reasoning_request::RetrySettings::from_provider(&provider);
    let mut transport = DirectTransportConfig::from_env();
    transport.oauth_api_url = Some(endpoint);
    struct RestoreRouterEnv(Option<std::ffi::OsString>, Option<std::ffi::OsString>);
    impl Drop for RestoreRouterEnv {
        fn drop(&mut self) {
            for (key, value) in [
                ("JCODE_ACTIVE_PROVIDER", self.0.take()),
                ("JCODE_ANTHROPIC_MODEL", self.1.take()),
            ] {
                match value {
                    Some(value) => jcode_base::env::set_var(key, value),
                    None => jcode_base::env::remove_var(key),
                }
            }
            jcode_base::provider::external::register_external_provider(
                jcode_base::provider::external::ANTHROPIC_RUNTIME,
                || Arc::new(AnthropicProvider::new()),
            );
        }
    }
    let mut restore_initial_provider = None;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _runtime_guard = runtime.enter();
    let router = if through_router {
        restore_initial_provider = Some(RestoreRouterEnv(
            jcode_env::var_os("JCODE_ACTIVE_PROVIDER"),
            jcode_env::var_os("JCODE_ANTHROPIC_MODEL"),
        ));
        jcode_base::env::set_var("JCODE_ACTIVE_PROVIDER", "openai");
        jcode_base::env::set_var("JCODE_INITIAL_PROVIDER_EXPLICIT", "1");
        jcode_base::env::set_var("JCODE_ANTHROPIC_MODEL", "claude-sonnet-4-6");
        for is_oauth in [true, false] {
            let scope = jcode_base::provider::anthropic_catalog_scope_for_route(is_oauth);
            jcode_base::provider::populate_anthropic_models_for_scope(
                &scope,
                vec!["claude-sonnet-4-6".into()],
            );
        }
        let provider = Arc::new(provider);
        jcode_base::provider::external::register_external_provider(
            jcode_base::provider::external::ANTHROPIC_RUNTIME,
            move || provider.clone(),
        );
        let router = jcode_base::provider::MultiProvider::from_auth_status(
            jcode_base::auth::AuthStatus::default(),
        );
        if router_case.is_some_and(|case| case.exhaust_alternate) {
            router
                .set_model("openai-api:gpt-5.4")
                .expect("construct configured exhaustion target runtime");
        }
        router.set_model("claude:claude-sonnet-4-6").unwrap();
        if router_case.is_some_and(|case| case.exhaust_alternate) {
            assert!(
                router.model_routes().iter().any(|route| route.available
                    && route.model == "gpt-5.4"
                    && route.api_method == "openai-api-key"),
                "exhaustion fixture requires an available exact OpenAI API model"
            );
        }
        Some(router)
    } else {
        None
    };
    let (decision, rolled_back) = runtime.block_on(async {
        if let Some(router) = &router {
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                let case = router_case.unwrap();
                let initial_result = if case.split {
                    router
                        .complete_split(&[], &[], "Test", "dynamic", None)
                        .await
                } else {
                    router.complete(&[], &[], "Test", None).await
                };
                let initial_error = match initial_result {
                    // The per-window account failover moves this window to
                    // the next pool login before any output, without a
                    // prompt and without touching the global preference.
                    Ok(mut stream) => {
                        while let Some(event) = stream.next().await {
                            let event = event.expect("moved window streams the alternate");
                            if matches!(event, StreamEvent::MessageEnd { .. }) {
                                assert_eq!(
                                    jcode_base::auth::claude::active_account_label().as_ref(),
                                    Some(&account_labels[0]),
                                    "a window move must not mutate global account preference"
                                );
                                assert_eq!(
                                    requests.load(Ordering::SeqCst),
                                    usize::from(!case.cached_first_rejection) + 1
                                );
                                return (RetryDecision::Complete, false);
                            }
                        }
                        panic!("moved window stream must end with MessageEnd");
                    }
                    Err(error) => error,
                };
                let initial_prompt =
                    jcode_provider_core::parse_failover_prompt_message(&initial_error.to_string())
                        .expect("exact account fallback prompt");
                assert_eq!(initial_prompt.from_provider, "claude");
                assert_eq!(initial_prompt.to_provider, "claude");
                let target_route = initial_prompt
                    .target_route
                    .expect("account-qualified target route");
                assert_eq!(
                    target_route,
                    format!("claude-oauth@{}:claude-sonnet-4-6", account_labels[1])
                );
                let initial_requests = usize::from(!case.cached_first_rejection);
                assert_eq!(
                    requests.load(Ordering::SeqCst),
                    initial_requests,
                    "no alternate HTTP request before accepting the prompt"
                );
                assert_eq!(
                    router.oauth_account_label().as_ref(),
                    Some(&account_labels[0])
                );
                assert_eq!(
                    jcode_base::auth::claude::active_account_label().as_ref(),
                    Some(&account_labels[0]),
                    "prompt must not mutate global account preference"
                );
                assert!(
                    jcode_base::provider::provider_unavailability_detail_for_account_label(
                        "claude",
                        Some(&account_labels[0])
                    )
                    .is_some()
                );
                assert!(
                    jcode_base::provider::provider_unavailability_detail_for_account_label(
                        "claude",
                        Some(&account_labels[1])
                    )
                    .is_none()
                );
                tokio::task::yield_now().await;
                assert_eq!(requests.load(Ordering::SeqCst), initial_requests);
                assert!(
                    jcode_base::provider::MultiProvider::is_failover_route_pool_approved(
                        &target_route
                    )
                );
                router
                    .set_model(&target_route)
                    .expect("explicitly accept exact account route");
                assert_eq!(
                    router.oauth_account_label().as_ref(),
                    Some(&account_labels[1])
                );
                assert_eq!(
                    jcode_base::auth::claude::active_account_label().as_ref(),
                    Some(&account_labels[0]),
                    "session-local selection must not rewrite global preference"
                );
                let result = if case.split {
                    router
                        .complete_split(&[], &[], "Test", "dynamic", None)
                        .await
                } else {
                    router.complete(&[], &[], "Test", None).await
                };
                if case.exhaust_alternate {
                    let error = result.err().expect("second account exhausted");
                    let prompt =
                        jcode_provider_core::parse_failover_prompt_message(&error.to_string())
                            .expect("configured cross-provider target after both accounts fail");
                    assert_eq!(prompt.from_provider, "claude");
                    assert_eq!(prompt.to_provider, "openai");
                    let cross_route = prompt
                        .target_route
                        .as_ref()
                        .expect("exact enrolled API target");
                    assert!(cross_route.starts_with("openai-api:"), "exhaustion target must retain explicitly enrolled API billing identity: {cross_route}");
                    assert!(
                        jcode_base::provider::MultiProvider::is_failover_route_pool_approved(
                            cross_route
                        )
                    );
                    assert_eq!(requests.load(Ordering::SeqCst), 2);
                    assert_eq!(
                        router.oauth_account_label().as_ref(),
                        Some(&account_labels[1])
                    );
                    assert_eq!(
                        jcode_base::auth::claude::active_account_label().as_ref(),
                        Some(&account_labels[0])
                    );
                    for label in &account_labels {
                        assert!(
                            jcode_base::provider::provider_unavailability_detail_for_account_label(
                                "claude",
                                Some(label)
                            )
                            .is_some(),
                            "each failed token retains its own cooldown"
                        );
                    }
                    assert!(!jcode_base::provider::has_eligible_alternate_account(
                        "claude"
                    ));
                    let next_error = if case.split {
                        router
                            .complete_split(&[], &[], "Test", "dynamic", None)
                            .await
                    } else {
                        router.complete(&[], &[], "Test", None).await
                    }
                    .err()
                    .expect("cached exhaustion must not make another HTTP request");
                    let next_prompt =
                        jcode_provider_core::parse_failover_prompt_message(&next_error.to_string())
                            .expect("cached exhaustion retains exact cross-provider prompt");
                    assert_eq!(next_prompt.target_route, prompt.target_route);
                    assert_eq!(requests.load(Ordering::SeqCst), 2);
                    return (RetryDecision::Yield(prompt.reason), false);
                }
                let mut stream = result.expect("explicitly selected second account must succeed");
                while let Some(event) = stream.next().await {
                    let event = event.expect("accepted stream must not expose first account error");
                    if matches!(event, StreamEvent::MessageEnd { .. }) {
                        assert_eq!(
                            router.oauth_account_label().as_ref(),
                            Some(&account_labels[1]),
                            "accepted alternate remains session-bound"
                        );
                        assert_eq!(
                            jcode_base::auth::claude::active_account_label().as_ref(),
                            Some(&account_labels[0]),
                            "accepted alternate never changes another session's preference"
                        );
                        assert_eq!(requests.load(Ordering::SeqCst), initial_requests + 1);
                        return (RetryDecision::Complete, false);
                    }
                }
                panic!("working account stream must end with MessageEnd");
            })
            .await
            .expect("router must switch accounts without 60s sleep")
        } else {
            let (tx, mut rx) = mpsc::channel(64);
            let task = tokio::spawn(run_stream_with_retries(
                Client::builder().no_proxy().build().unwrap(),
                "access-first".into(),
                true,
                ApiRequest {
                    model: "claude-sonnet-4-6".into(),
                    max_tokens: 1024,
                    system: None,
                    messages: vec![],
                    tools: None,
                    metadata: None,
                    thinking: None,
                    output_config: None,
                    temperature: None,
                    service_tier: None,
                    stream: true,
                },
                tx,
                Arc::new(RwLock::new(None)),
                {
                    let pin = AccountPinSlot::default();
                    pin.set(Some(AccountPin::new(account_labels[0].clone(), None)));
                    pin
                },
                "claude-sonnet-4-6".into(),
                "test-session".into(),
                Arc::new(std::sync::RwLock::new("claude-sonnet-4-6".into())),
                transport,
                retry_settings,
            ));
            let result = tokio::time::timeout(std::time::Duration::from_secs(3), async {
                let mut rolled_back = false;
                while let Some(event) = rx.recv().await {
                    match event {
                        Err(error) => {
                            return (RetryDecision::Yield(error.to_string()), rolled_back);
                        }
                        Ok(StreamEvent::RetryRollback { .. }) => rolled_back = true,
                        Ok(StreamEvent::ConnectionPhase {
                            phase: ConnectionPhase::Retrying { .. },
                        }) => {
                            return (RetryDecision::Retry, rolled_back);
                        }
                        _ => {}
                    }
                }
                panic!("retry loop ended without error or retry decision");
            })
            .await;
            task.abort();
            let _ = task.await;
            result.expect("account decision must not wait for Retry-After")
        }
    });
    drop(restore_initial_provider);
    server.join().unwrap();
    (decision, requests.load(Ordering::SeqCst), rolled_back)
}
