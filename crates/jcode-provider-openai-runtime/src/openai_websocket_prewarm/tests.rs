// Purpose: Exercise handshake identity, expiration, cancellation and speculative socket adoption.
// Invariants: Expired credentials cannot rotate during speculation. The live continuation probe stays ignored.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/tests.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: rustls [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]

use super::*;

#[test]
fn oauth_routing_header_identity_tracks_model_and_every_tier() {
    for id_token_only in [false, true] {
        let mut creds = credentials();
        if id_token_only {
            creds.id_token = Some("id-token".into());
        } else {
            creds.refresh_token = "refresh-token".into();
        }
        let original = prewarm_identity(&creds, Some("gpt-6.1-sol"), None);
        for tier in ["priority", "ultrafast"] {
            assert_ne!(
                original,
                prewarm_identity(&creds, Some("gpt-6.1-sol"), Some(tier))
            );
        }
        assert_ne!(
            prewarm_identity(&creds, Some("gpt-6.1-sol"), Some("priority")),
            prewarm_identity(&creds, Some("gpt-6.1-sol"), Some("ultrafast"))
        );
        assert_ne!(
            original,
            prewarm_identity(&creds, Some("other-model"), None)
        );
    }
}

#[test]
fn oauth_routing_header_omits_invalid_values_like_upstream() {
    for (model, tier) in [
        (Some("model\r\ninjected: true"), None),
        (Some("model"), Some("ultrafast\r\ninjected: true")),
        (None, Some("ultrafast")),
    ] {
        assert!(routing_header(true, model, tier).is_none());
    }
}

#[test]
fn handshake_identity_tracks_header_mode_not_nonultrafast_tier() {
    let creds = credentials();
    let standard = prewarm_identity(&creds, None, None);
    for tier in ["default", "auto", "priority", "fast", "flex"] {
        assert_eq!(standard, prewarm_identity(&creds, None, Some(tier)));
    }
    assert_ne!(standard, prewarm_identity(&creds, None, Some("ultrafast")));
}

#[tokio::test]
async fn ready_prewarm_requires_matching_handshake_header_mode() {
    for tier in [None, Some("ultrafast")] {
        let (mut state, server) = crate::tests::test_persistent_ws_state().await;
        state.identity = prewarm_identity(&credentials(), Some("gpt-6-astra"), tier);
        let request = serde_json::json!({"model":"gpt-6-astra", "service_tier":"ultrafast"});
        let slot = PrewarmSlot::default();
        let (sender, ready) = oneshot::channel();
        assert!(sender.send(state).is_ok());
        *slot.0.lock().unwrap() = Some(PrewarmJob {
            request: Arc::new(prewarm_request(&request)),
            started_at: Instant::now(),
            ready,
            task: tokio::spawn(std::future::pending()),
        });
        assert_eq!(
            slot.take_ready(&request, &credentials()).is_some(),
            tier == Some("ultrafast")
        );
        server.abort();
    }
}

fn credentials() -> CodexCredentials {
    CodexCredentials {
        access_token: "test-access".into(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    }
}

#[test]
fn v2_handshake_preserves_api_key_and_oauth_authentication() {
    let mut creds = credentials();
    let api = websocket_request(&creds, "test-access", Some("test-session"), None, None).unwrap();
    assert_eq!(api.headers()["OpenAI-Beta"], WEBSOCKET_V2_BETA);
    assert_eq!(api.headers()["Authorization"], "Bearer test-access");
    assert!(!api.headers().contains_key("originator"));
    assert!(!api.headers().contains_key("chatgpt-account-id"));
    assert!(!api.headers().contains_key("session-id"));
    creds.refresh_token = "test-refresh".into();
    creds.account_id = Some("test-account".into());
    let oauth = websocket_request(&creds, "test-access", Some("test-session"), None, None).unwrap();
    assert_eq!(oauth.headers()["OpenAI-Beta"], WEBSOCKET_V2_BETA);
    assert_eq!(oauth.headers()["Authorization"], "Bearer test-access");
    assert_eq!(oauth.headers()["originator"], ORIGINATOR);
    assert_eq!(oauth.headers()["session-id"], "test-session");
    assert_eq!(oauth.headers()["chatgpt-account-id"], "test-account");
}

#[tokio::test]
async fn foreground_cancels_matching_unfinished_warmup_without_waiting() {
    let request = serde_json::json!({"model":"gpt-5.6-sol", "input":[]});
    let slot = PrewarmSlot::default();
    let (sender, ready) = oneshot::channel();
    let task = tokio::spawn(async move {
        let _sender = sender;
        std::future::pending::<()>().await;
    });
    let abort = task.abort_handle();
    *slot.0.lock().unwrap() = Some(PrewarmJob {
        request: Arc::new(prewarm_request(&request)),
        started_at: Instant::now(),
        ready,
        task,
    });
    assert!(slot.take_ready(&request, &credentials()).is_none());
    tokio::task::yield_now().await;
    assert!(abort.is_finished(), "cancelled warmup must not detach");
    assert!(slot.0.lock().unwrap().is_none());
}

#[tokio::test]
async fn large_prewarm_settings_share_task_backing_and_isolate_caller_mutations() {
    let mut request = serde_json::json!({
        "model": "test-model",
        "instructions": "static instructions ".repeat(32_768),
        "tools": [{"type": "function", "name": "large_schema", "parameters": {
            "type": "object", "properties": {"data": {
                "type": "string", "description": "schema description ".repeat(32_768)
            }}
        }}],
        "input": [{"role": "user", "content": "private conversation"}]
    });
    let expected_wire = serde_json::to_string(&prewarm_request(&request)).unwrap();
    let credentials = Arc::new(RwLock::new(credentials()));
    // Keep the task suspended before any network activity.
    let _credentials_guard = credentials.write().await;
    let slot = Arc::new(PrewarmSlot::default());
    slot.start(Arc::clone(&credentials), &request);
    tokio::task::yield_now().await;
    let (backing, abort) = {
        let guard = slot.0.lock().unwrap();
        let job = guard.as_ref().unwrap();
        assert_eq!(
            Arc::strong_count(&job.request),
            2,
            "job and task must share one Value"
        );
        (Arc::clone(&job.request), job.task.abort_handle())
    };
    assert_eq!(
        serde_json::to_string(backing.as_ref()).unwrap(),
        expected_wire
    );

    slot.start(Arc::clone(&credentials), &request);
    assert!(
        Arc::ptr_eq(&slot.0.lock().unwrap().as_ref().unwrap().request, &backing),
        "equivalent settings must retain the original job"
    );
    request["instructions"] = serde_json::json!("changed instructions");
    request["tools"][0]["parameters"]["properties"]["data"]["description"] =
        serde_json::json!("changed schema");
    assert_eq!(
        serde_json::to_string(backing.as_ref()).unwrap(),
        expected_wire
    );
    assert_ne!(backing.as_ref(), &prewarm_request(&request));

    slot.start(Arc::clone(&credentials), &request);
    assert!(
        !Arc::ptr_eq(&slot.0.lock().unwrap().as_ref().unwrap().request, &backing),
        "changed settings must replace the job"
    );
    tokio::task::yield_now().await;
    assert!(abort.is_finished(), "replacement must cancel the old task");
    assert_eq!(Arc::strong_count(&backing), 1);
    slot.clear();
}

#[tokio::test]
async fn expired_credentials_are_not_refreshed_by_speculation() {
    let mut creds = credentials();
    creds.refresh_token = "must-never-be-sent-to-refresh-endpoint".into();
    creds.expires_at = Some(0);
    let credentials = Arc::new(RwLock::new(creds));
    let slot = Arc::new(PrewarmSlot::default());
    slot.start(
        Arc::clone(&credentials),
        &serde_json::json!({"model":"gpt-5.6-sol"}),
    );
    tokio::task::yield_now().await;
    let mut job = slot.0.lock().unwrap().take().unwrap();
    assert!(
        matches!(
            job.ready.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ),
        "expired credentials should be rejected immediately, without networking"
    );
    assert_eq!(credentials.read().await.access_token, "test-access");
}

#[tokio::test]
async fn expired_ready_warmup_is_closed_instead_of_adopted() {
    let (mut state, server) = crate::tests::test_persistent_ws_state().await;
    state.identity = prewarm_identity(&credentials(), None, None);
    let request = serde_json::json!({"model":"gpt-5.6-sol", "input":[]});
    let slot = PrewarmSlot::default();
    let (sender, ready) = oneshot::channel();
    assert!(sender.send(state).is_ok());
    *slot.0.lock().unwrap() = Some(PrewarmJob {
        request: Arc::new(prewarm_request(&request)),
        started_at: Instant::now() - PREWARM_TTL,
        ready,
        task: tokio::spawn(std::future::pending()),
    });
    assert!(slot.take_ready(&request, &credentials()).is_none());
    tokio::time::timeout(Duration::from_secs(1), server)
        .await
        .expect("expired socket should close")
        .expect("socket server");
}

#[test]
fn warmup_only_prepares_settings_and_keeps_original_request_unchanged() {
    let request = serde_json::json!({
        "model": "gpt-5.6-sol", "instructions": "static context",
        "tools": [{"type":"function", "name":"test"}],
        "input": [{"type":"function_call_output", "call_id":"pending", "output":"secret"}],
        "stream": true, "background": false, "store": false,
        "previous_response_id": "old_chain", "reasoning": {"effort":"low"}
    });
    let warm = prewarm_request(&request);
    assert_eq!(warm["type"], "response.create");
    assert_eq!(warm["generate"], false);
    assert_eq!(warm["input"], serde_json::json!([]));
    assert_eq!(warm["store"], false);
    for key in ["stream", "background", "previous_response_id"] {
        assert!(warm.get(key).is_none(), "unexpected warmup field: {key}");
    }
    for key in ["instructions", "tools", "reasoning", "model"] {
        assert_eq!(warm[key], request[key]);
    }
    assert_eq!(request["input"][0]["output"], "secret");
    assert!(request.get("generate").is_none());
}

#[test]
fn warmup_compatibility_compares_all_settings_but_not_conversation_input() {
    let request = serde_json::json!({
        "model":"gpt-5.6-sol", "instructions":"static", "input":[], "tools":[],
        "store":false, "reasoning":{"effort":"low"}, "service_tier":"auto",
        "max_output_tokens":100, "prompt_cache_key":"a", "prompt_cache_retention":"24h",
        "parallel_tool_calls":false, "tool_choice":"auto", "include":["reasoning.encrypted_content"],
        "context_management":[{"type":"compaction", "compact_threshold":1000}]
    });
    let mut next = request.clone();
    next["input"] = serde_json::json!([{"role":"user", "content":"new message"}]);
    assert_eq!(prewarm_request(&request), prewarm_request(&next));
    for key in request
        .as_object()
        .unwrap()
        .keys()
        .filter(|key| key.as_str() != "input")
    {
        let mut changed = next.clone();
        changed.as_object_mut().unwrap().remove(key);
        assert_ne!(
            prewarm_request(&request),
            prewarm_request(&changed),
            "must compare {key}"
        );
    }
}

/// Exercises the production provider against the configured OpenAI account,
/// independent of the running Jcode daemon. Uses a few short generations.
/// Timings are observations, not a statistically valid speedup benchmark.
#[tokio::test]
#[ignore = "uses configured OpenAI credentials and real model requests"]
async fn live_openai_v2_prewarm_and_continuation() -> Result<()> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let creds = jcode_base::auth::codex::load_credentials()?;
    let model =
        jcode_env::var("JCODE_OPENAI_LIVE_MODEL").unwrap_or_else(|_| "gpt-5.6-sol".to_string());
    let system = "Reply to each message with exactly OK. Do not use tools.";
    let messages = vec![ChatMessage::user("Connection test.")];
    let mut times = Vec::new();
    for warmed in [false, true] {
        let provider = OpenAIProvider::new(creds.clone());
        provider.set_model(&model)?;
        provider.set_transport("websocket")?;
        provider.set_reasoning_effort("low")?;
        if warmed {
            let started = Instant::now();
            provider.prewarm(&[], system).await;
            tokio::time::timeout(PREWARM_TIMEOUT + Duration::from_secs(1), async {
                while !provider.prewarm.is_ready() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .context("live warmup never became ready")?;
            eprintln!("v2 warmup ready in {}ms", started.elapsed().as_millis());
        }
        let start = Instant::now();
        let mut stream = provider.complete(&messages, &[], system, None).await?;
        let mut text = String::new();
        let mut connection = String::new();
        let mut first_text_ms = None;
        while let Some(event) = stream.next().await {
            match event? {
                StreamEvent::TextDelta(delta) => {
                    first_text_ms.get_or_insert_with(|| start.elapsed().as_millis());
                    text.push_str(&delta);
                }
                StreamEvent::ConnectionType { connection: value } => connection = value,
                _ => {}
            }
        }
        anyhow::ensure!(text.trim() == "OK", "unexpected live response");
        anyhow::ensure!(
            connection.starts_with("websocket"),
            "live request fell back to {connection}"
        );
        if warmed {
            anyhow::ensure!(
                connection.contains("persistent-reuse"),
                "warm socket was not consumed: {connection}"
            );
            let mut continuation = messages.clone();
            continuation.push(ChatMessage::assistant_text(&text));
            continuation.push(ChatMessage::user("Continuation test."));
            let mut stream = provider.complete(&continuation, &[], system, None).await?;
            let mut continued = String::new();
            while let Some(event) = stream.next().await {
                if let StreamEvent::TextDelta(delta) = event? {
                    continued.push_str(&delta);
                }
            }
            anyhow::ensure!(continued.trim() == "OK", "live continuation failed");
            anyhow::ensure!(
                provider
                    .persistent_ws
                    .lock()
                    .await
                    .as_ref()
                    .is_some_and(|state| state.message_count == 2),
                "continuation did not retain the warmed response chain"
            );
        }
        times.push((warmed, first_text_ms, connection));
    }
    eprintln!("v2 observed foreground time-to-first-text (one sample each): {times:?}");
    Ok(())
}
