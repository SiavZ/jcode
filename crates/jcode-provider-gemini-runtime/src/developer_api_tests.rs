// Purpose: Inspect real HTTP request bodies and verify 404 handling, live thought delivery and thinking fallback.
// Invariants: Use ephemeral loopback listeners and require the first thought before releasing the rest of the response.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/developer_api_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: tokio-stream [test]
use super::tests::EnvVarGuard;
use super::*;

#[test]
fn direct_neon_404_preserves_selected_model_and_original_error() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio_stream::StreamExt;
    let _lock = jcode_base::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let _key = EnvVarGuard::set_value("GEMINI_API_KEY", "loopback-key");
    let _force = EnvVarGuard::set_value("JCODE_GEMINI_FORCE_OAUTH", "false");
    let _version = EnvVarGuard::set_value("GEMINI_API_VERSION", "v1beta");
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let _endpoint = EnvVarGuard::set_value("GEMINI_API_ENDPOINT", &endpoint);
            let server = tokio::spawn(async move {
                let mut reader = BufReader::new(listener.accept().await.unwrap().0);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                assert!(
                    line.starts_with(
                        "POST /v1beta/models/gemini-4-neon:streamGenerateContent?alt=sse "
                    ),
                    "unexpected request line: {line}"
                );
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                reader.read_exact(&mut vec![0; length]).await.unwrap();
                reader
                    .get_mut()
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
            });
            let mut provider = GeminiProvider::new();
            provider.client = reqwest::Client::builder().no_proxy().build().unwrap();
            provider.set_model("gemini:gemini-4-neon").unwrap();
            let mut events = provider.complete(&[], &[], "test", None).await.unwrap();
            let err = loop {
                if let Err(err) = events.next().await.expect("terminal model error") {
                    break err;
                }
            };
            assert!(err.to_string().contains("gemini-4-neon"));
            assert!(format!("{err:#}").contains("HTTP 404"));
            assert_eq!(provider.model(), "gemini-4-neon");
            server.await.unwrap();
        });
}

#[test]
fn developer_api_streams_thoughts_live_over_sse() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio_stream::StreamExt;
    let _lock = jcode_base::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    std::fs::create_dir_all(home.path().join("cache")).unwrap();
    std::fs::write(home.path().join("cache/models_dev_pricing.json"), r#"{
      "cached_at_unix_secs":2000000000,
      "providers":{"google":{"actual-version":{"input_usd_per_mtok":2,"output_usd_per_mtok":10,"cache_read_usd_per_mtok":0.5}}}}
    "#).unwrap();
    let _key = EnvVarGuard::set_value("GEMINI_API_KEY", "loopback-key");
    let _force = EnvVarGuard::set_value("JCODE_GEMINI_FORCE_OAUTH", "false");
    let _version = EnvVarGuard::set_value("GEMINI_API_VERSION", "v1beta");
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let _endpoint = EnvVarGuard::set_value("GEMINI_API_ENDPOINT", &endpoint);
            let (release_chunk2_tx, release_chunk2_rx) = tokio::sync::oneshot::channel::<()>();
            let server = tokio::spawn(async move {
                let mut reader = BufReader::new(listener.accept().await.unwrap().0);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                assert!(
                    line.starts_with(
                        "POST /v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse "
                    ),
                    "unexpected request line: {line}"
                );
                let mut length = 0usize;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0u8; length];
                reader.read_exact(&mut body).await.unwrap();
                let req_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(
                    req_json["contents"][0]["parts"],
                    json!([
                        {"inlineData":{"mimeType":"video/mp4", "data":"AAAAAGZ0eXA="}},
                        {"text":"Watch this"}
                    ])
                );
                assert_eq!(
                    req_json["generationConfig"]["thinkingConfig"]["includeThoughts"],
                    serde_json::json!(true),
                    "request must enable includeThoughts: {req_json}"
                );

                let stream = reader.get_mut();
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
                stream
                    .write_all(
                        b"data: {\"modelVersion\":\"actual-version\",\"usageMetadata\":{\"promptTokenCount\":12,\"cachedContentTokenCount\":8},\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"First thought chunk.\",\"thought\":true}]}}]}\r\n\r\n",
                    )
                    .await
                    .unwrap();
                stream.flush().await.unwrap();

                // Hold the stream open until the client actually receives the
                // first ThinkingDelta! Proves incremental live streaming (not
                // buffered until EOF).
                release_chunk2_rx.await.unwrap();

                stream
                    .write_all(
                        b"data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\" Second thought chunk.\",\"thought\":true}]}}]}\r\n\r\n",
                    )
                    .await
                    .unwrap();
                stream
                    .write_all(
                        b"data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Final answer.\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":12,\"candidatesTokenCount\":4,\"thoughtsTokenCount\":20}}\r\n\r\n",
                    )
                    .await
                    .unwrap();
                stream.flush().await.unwrap();
            });

            let mut provider = GeminiProvider::new();
            provider.client = reqwest::Client::builder().no_proxy().build().unwrap();
            provider.set_model("gemini:gemini-2.5-pro").unwrap();
            let messages = [Message::user_with_images(
                "Watch this",
                vec![("video/mp4".into(), "AAAAAGZ0eXA=".into())],
            )];
            let mut events = provider.complete(&messages, &[], "test", None).await.unwrap();

            let mut release_tx = Some(release_chunk2_tx);
            let mut saw_route = false;
            let mut thoughts = Vec::new();
            let mut texts = Vec::new();
            let mut prices = vec![];
            let mut saw_thinking_start = false;
            let mut saw_thinking_end = false;
            let mut saw_thinking_done = false;
            let mut saw_message_end = false;

            while let Some(ev) = events.next().await {
                match ev.unwrap() {
                    StreamEvent::ServingRoute { model, auth_method } => {
                        assert!(!saw_route, "a second route would reset accepted evidence");
                        assert_eq!(model, "gemini-2.5-pro");
                        assert_eq!(auth_method, jcode_provider_core::ServingAuth::ApiKey);
                        saw_route = true;
                    }
                    StreamEvent::ResolvedModel { model } => {
                        assert!(saw_route);
                        assert_eq!(model, "actual-version");
                    }
                    StreamEvent::TokenUsage { .. } => assert!(saw_route),
                    StreamEvent::MeteredCost(nanos) => {
                        assert!(saw_route);
                        prices.push(nanos);
                    }
                    StreamEvent::ThinkingStart => saw_thinking_start = true,
                    StreamEvent::ThinkingDelta(delta) => {
                        thoughts.push(delta);
                        if let Some(tx) = release_tx.take() {
                            // Received live BEFORE server wrote chunk 2!
                            let _ = tx.send(());
                        }
                    }
                    StreamEvent::ThinkingEnd => saw_thinking_end = true,
                    StreamEvent::ThinkingDone { .. } => saw_thinking_done = true,
                    StreamEvent::TextDelta(delta) => texts.push(delta),
                    StreamEvent::MessageEnd { stop_reason } => {
                        assert_eq!(stop_reason.as_deref(), Some("stop"));
                        let spend = jcode_base::provider_activity::spend_snapshot("gemini").unwrap();
                        assert_eq!(prices, vec![Some(252_000)]);
                        // 4 fresh, 8 cached, 4 answer and 20 thought tokens.
                        assert!((spend.all_time_usd - 0.000252).abs() < 1e-12, "{spend:?}");
                        assert_eq!(spend.all_time_unpriced_requests, 0);
                        saw_message_end = true;
                    }
                    _ => {}
                }
            }

            assert!(saw_route);
            assert!(saw_thinking_start);
            assert!(saw_thinking_end);
            assert!(saw_thinking_done);
            assert!(saw_message_end);
            assert_eq!(
                thoughts,
                vec!["First thought chunk.", " Second thought chunk."]
            );
            assert_eq!(texts, vec!["Final answer."]);
            server.await.unwrap();
        });
}

#[test]
fn developer_api_retries_without_thinking_config_when_rejected() {
    developer_rejection_case(
        "Unknown name \"thinkingConfig\" at 'generation_config'",
        false,
        false,
    );
}

#[test]
fn terminal_gemini_rejections_do_not_repair_or_learn_schema() {
    for message in [
        "Unknown name \"thinkingConfig\" at 'generation_config'",
        "Unknown name \"dependentRequired\" at 'request.tools[0].function_declarations[1].parameters': Cannot find field.",
    ] {
        developer_rejection_case(message, true, false);
    }
    developer_rejection_case("503 resource unavailable", true, true);
    assert!(is_vpc_sc_error(&anyhow::anyhow!(
        "SECURITY_POLICY_VIOLATED"
    )));
    assert!(!is_vpc_sc_error(
        &anyhow::anyhow!("hosted turn explicitly cancelled").context("SECURITY_POLICY_VIOLATED")
    ));
}

fn developer_rejection_case(message: &'static str, terminal: bool, inline: bool) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio_stream::StreamExt;
    let _lock = jcode_base::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let _key = EnvVarGuard::set_value("GEMINI_API_KEY", "loopback-key");
    let _force = EnvVarGuard::set_value("JCODE_GEMINI_FORCE_OAUTH", "false");
    let _version = EnvVarGuard::set_value("GEMINI_API_VERSION", "v1beta");
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let _endpoint = EnvVarGuard::set_value("GEMINI_API_ENDPOINT", &endpoint);
            let server = tokio::spawn(async move {
                for attempt in 0..if terminal { 1 } else { 2 } {
                    let mut reader = BufReader::new(listener.accept().await.unwrap().0);
                    let mut line = String::new();
                    reader.read_line(&mut line).await.unwrap();
                    assert!(line.starts_with("POST /v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse "));
                    let mut length = 0usize;
                    loop {
                        line.clear();
                        assert!(reader.read_line(&mut line).await.unwrap() > 0);
                        if line == "\r\n" {
                            break;
                        }
                        if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                            length = n.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0u8; length];
                    reader.read_exact(&mut body).await.unwrap();
                    let req_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    let stream = reader.get_mut();
                    if attempt == 0 {
                        assert_eq!(
                            req_json["generationConfig"]["thinkingConfig"]["includeThoughts"],
                            serde_json::json!(true)
                        );
                        let mut error = json!({"error":{"code":400,"message":format!("Invalid JSON payload received. {message}")}});
                        if terminal {
                            error["error"]["details"] = json!([{"cause":"tool outcome unknown: receipt missing"}]);
                        }
                        let (status, content_type, err_body) = if inline {
                            ("200 OK", "text/event-stream", format!("data: {error}\n\n"))
                        } else {
                            ("400 Bad Request", "application/json", error.to_string())
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            err_body.len(),
                            err_body
                        );
                        stream.write_all(resp.as_bytes()).await.unwrap();
                    } else {
                        assert!(
                            req_json.get("generationConfig").is_none(),
                            "retry must omit generationConfig: {req_json}"
                        );
                        stream
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Fallback ok\"}]},\"finishReason\":\"STOP\"}]}\r\n\r\n",
                            )
                            .await
                            .unwrap();
                    }
                    stream.flush().await.unwrap();
                }
                listener
            });

            let mut provider = GeminiProvider::new();
            provider.client = reqwest::Client::builder().no_proxy().build().unwrap();
            provider.set_model("gemini:gemini-2.5-flash").unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                let mut events = provider.complete(&[], &[], "test", None).await.unwrap();
                let mut texts = Vec::new();
                let mut errors = Vec::new();
                let listener = server.await.unwrap();
                loop {
                    tokio::select! {
                        biased;
                        _ = listener.accept() => panic!("unexpected Gemini replay"),
                        event = events.next() => match event {
                            Some(Ok(StreamEvent::TextDelta(delta))) => texts.push(delta),
                            Some(Ok(_)) => (),
                            Some(Err(err)) => errors.push(jcode_provider_core::recovery::turn_stop(&err.to_string())),
                            None => break,
                        }
                    }
                }
                if terminal {
                    assert_eq!(errors, [Some(jcode_provider_core::recovery::TurnStop::Unknown)]);
                    assert!(texts.is_empty());
                    assert!(!home.path().join("schema-quirks.json").exists());
                } else {
                    assert!(errors.is_empty());
                    assert_eq!(texts, vec!["Fallback ok"]);
                }
            }).await.expect("Gemini rejection fixture stalled or missed an expected request");
        });
}
