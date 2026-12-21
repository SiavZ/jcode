// Purpose: Exercise paginated discovery, regional Opus routing, request limits, tool schemas and usage conversion.
// Invariants: Use a bounded loopback AWS fixture and preserve explicit profiles and independent cache counters.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/tests/inference.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/default_model.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/request.rs
// ├── crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: aws-config [test]
// ├── external: aws-credential-types [test]
// ├── external: aws-sdk-bedrock [test]
// ├── external: aws-sdk-bedrockruntime [test]
// ├── external: aws-types [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[cfg(feature = "aws-sdk")]
#[test]
fn inference_profile_discovery_reads_all_sdk_pages() {
    use std::io::{BufRead, Write};
    let _guard = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", home.path().to_str().unwrap());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        for index in 0..6 {
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "SDK catalog request timed out"
                        );
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(err) => panic!("accept: {err}"),
                }
            };
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&stream);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            if index == 5 {
                let body = r#"{"message":"access denied"}"#;
                write!(stream, "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                continue;
            }
            let page = index % 3;
            let body = if page == 0 {
                assert!(request.contains("/foundation-models"));
                json!({"modelSummaries": []})
            } else {
                assert!(request.contains("/inference-profiles"));
                if page == 2 { assert!(request.contains("nextToken=second-page")); }
                let mut body = json!({"inferenceProfileSummaries": [{
                    "inferenceProfileName": format!("profile-{index}"),
                    "inferenceProfileId": format!("profile-{index}"),
                    "inferenceProfileArn": format!("arn:aws:bedrock:us-east-1:123456789012:inference-profile/profile-{index}"),
                    "type": "SYSTEM_DEFINED", "status": "ACTIVE", "models": []
                }]});
                if page == 1 { body["nextToken"] = json!("second-page"); }
                body
            }.to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let config = aws_sdk_bedrock::config::Builder::new()
            .behavior_version(aws_config::BehaviorVersion::latest())
            .region(aws_types::region::Region::new("us-east-1"))
            .credentials_provider(aws_credential_types::Credentials::new(
                "test", "test", None, None, "test",
            ))
            .endpoint_url(endpoint)
            .build();
        let client = BedrockControlClient::from_conf(config);
        let provider = BedrockProvider::new();
        let (_, profiles) = provider.refresh_catalog_with_client(&client).await.unwrap();
        assert!(profiles.contains(&"profile-1".into()));
        assert!(profiles.contains(&"profile-2".into()));
        assert!(provider.refresh_catalog_with_client(&client).await.is_err());
        assert_eq!(
            *provider.fetched_inference_profiles.read().unwrap(),
            profiles
        );
    });
    server.join().unwrap();
}

#[test]
fn opus_low_effort_default_and_explicit_overrides() {
    let _guard = lock_test_env();
    let _model = EnvVarGuard::remove("JCODE_BEDROCK_MODEL");
    let _effort = EnvVarGuard::remove("JCODE_BEDROCK_EFFORT");
    let p = BedrockProvider::new();
    assert_eq!(p.reasoning_effort().as_deref(), Some("low"));
    #[cfg(feature = "aws-sdk")]
    assert_eq!(
        p.additional_request_fields().unwrap(),
        Some(BedrockProvider::json_to_document(
            &json!({"output_config": {"effort": "low"}})
        ))
    );
    p.set_reasoning_effort("max").unwrap();
    assert_eq!(p.fork().reasoning_effort().as_deref(), Some("max"));
    #[cfg(feature = "aws-sdk")]
    assert_eq!(
        p.additional_request_fields().unwrap(),
        Some(BedrockProvider::json_to_document(
            &json!({"output_config": {"effort": "max"}})
        ))
    );
    assert!(p.set_reasoning_effort("disabled").is_err());
    assert_eq!(p.reasoning_effort().as_deref(), Some("max"));
    p.set_reasoning_effort("default").unwrap();
    assert_eq!(p.reasoning_effort().as_deref(), Some("low"));
    p.set_model("anthropic.claude-3-5-sonnet-20241022-v2:0")
        .unwrap();
    assert_eq!(p.reasoning_effort(), None);
    #[cfg(feature = "aws-sdk")]
    assert_eq!(p.additional_request_fields().unwrap(), None);
    let _effort = EnvVarGuard::set("JCODE_BEDROCK_EFFORT", "high");
    assert_eq!(
        BedrockProvider::new().reasoning_effort().as_deref(),
        Some("high")
    );
    #[cfg(feature = "aws-sdk")]
    {
        let _effort = EnvVarGuard::set("JCODE_BEDROCK_EFFORT", "invalid");
        assert!(BedrockProvider::new().additional_request_fields().is_err());
    }
}

#[test]
fn opus_default_routes_stay_in_geography() {
    for (regions, prefix) in [
        (
            vec!["us-east-1", "us-east-2", "us-west-1", "us-west-2"],
            "us",
        ),
        (
            vec![
                "eu-central-1",
                "eu-central-2",
                "eu-north-1",
                "eu-south-1",
                "eu-south-2",
                "eu-west-1",
                "eu-west-3",
            ],
            "eu",
        ),
        (vec!["ap-southeast-2", "ap-southeast-4"], "au"),
        (vec!["ap-northeast-1", "ap-northeast-3"], "jp"),
    ] {
        for region in regions {
            assert_eq!(
                BedrockProvider::opus_default_route(DEFAULT_MODEL, Some(region)).unwrap(),
                format!("{prefix}.{DEFAULT_MODEL}")
            );
        }
    }
    assert_eq!(
        BedrockProvider::opus_default_route(DEFAULT_MODEL, Some("eu-west-2")).unwrap(),
        DEFAULT_MODEL
    );
    for region in [
        None,
        Some("ap-southeast-1"),
        Some("ap-northeast-2"),
        Some("ca-central-1"),
        Some("ca-west-1"),
        Some("us-gov-west-1"),
        Some("cn-north-1"),
        Some("sa-east-1"),
        Some("unknown"),
    ] {
        let error = BedrockProvider::opus_default_route(DEFAULT_MODEL, region).unwrap_err();
        assert!(error.to_string().contains("explicit inference profile"));
    }
}

#[test]
fn opus_explicit_routes_and_metadata() {
    for prefix in ["us.", "eu.", "au.", "jp.", "global."] {
        let model = format!("{prefix}{DEFAULT_MODEL}");
        assert_eq!(
            BedrockProvider::opus_default_route(&model, Some("ap-south-1")).unwrap(),
            model
        );
        assert!(BedrockProvider::is_bedrock_model_id(&model));
        assert_eq!(
            BedrockProvider::foundation_model_id_from_profile_id(&model).as_deref(),
            Some(DEFAULT_MODEL)
        );
        let info = BedrockProvider::model_info(&model);
        assert_eq!(info.context_tokens, 1_000_000);
        assert_eq!(info.max_output_tokens, 128_000);
        assert!(info.supports_tools && info.supports_vision && info.supports_reasoning);
        assert!(info.pricing.is_none());
    }
    let arn = "arn:aws:bedrock:us-east-1:123456789012:application-inference-profile/custom";
    assert_eq!(BedrockProvider::opus_default_route(arn, None).unwrap(), arn);
}

#[test]
fn opus_default_ignores_cached_global_routes_and_preserves_explicit_choice() {
    let _guard = lock_test_env();
    let _model = EnvVarGuard::remove("JCODE_BEDROCK_MODEL");
    let p = BedrockProvider::new();
    assert_eq!(p.model(), DEFAULT_MODEL);
    let global = format!("global.{DEFAULT_MODEL}");
    p.inference_profile_routes
        .write()
        .unwrap()
        .insert(DEFAULT_MODEL.to_string(), global.clone());
    *p.fetched_inference_profiles.write().unwrap() = vec![global.clone()];
    assert!(!p.replace_placeholder_default_model(&global));
    p.set_model(DEFAULT_MODEL).unwrap();
    assert_eq!(p.model(), DEFAULT_MODEL);
    assert!(p.all_display_models().contains(&DEFAULT_MODEL.to_string()));
    p.set_model(&global).unwrap();
    assert_eq!(p.model(), global);
    let _model = EnvVarGuard::set("JCODE_BEDROCK_MODEL", &global);
    assert_eq!(BedrockProvider::new().model(), global);
}

#[cfg(feature = "aws-sdk")]
#[test]
fn opus_request_omits_sampling_overrides_but_preserves_limits() {
    let _guard = lock_test_env();
    let _temperature = EnvVarGuard::set("JCODE_BEDROCK_TEMPERATURE", "0.2");
    let _top_p = EnvVarGuard::set("JCODE_BEDROCK_TOP_P", "0.8");
    let _tokens = EnvVarGuard::set("JCODE_BEDROCK_MAX_TOKENS", "8192");
    let _stops = EnvVarGuard::set("JCODE_BEDROCK_STOP_SEQUENCES", "END, STOP");
    for prefix in ["", "us.", "eu.", "au.", "jp.", "global."] {
        let config =
            BedrockProvider::inference_config(&format!("{prefix}{DEFAULT_MODEL}")).unwrap();
        assert_eq!(config.temperature(), None);
        assert_eq!(config.top_p(), None);
        assert_eq!(config.max_tokens(), Some(8192));
        assert_eq!(config.stop_sequences(), &["END", "STOP"]);
    }
    let old =
        BedrockProvider::inference_config("anthropic.claude-3-5-sonnet-20241022-v2:0").unwrap();
    assert_eq!(old.temperature(), Some(0.2));
    assert_eq!(old.top_p(), Some(0.8));
    let _tokens = EnvVarGuard::remove("JCODE_BEDROCK_MAX_TOKENS");
    let _stops = EnvVarGuard::remove("JCODE_BEDROCK_STOP_SEQUENCES");
    assert!(BedrockProvider::inference_config(DEFAULT_MODEL).is_none());
}

#[cfg(feature = "aws-sdk")]
#[tokio::test]
async fn bedrock_terminal_usage_precedes_end_even_without_a_listener() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static RECORDED: AtomicUsize = AtomicUsize::new(0);
    let record: UsageRecorder = |model, report| {
        Box::pin(async move {
            assert_eq!(model, "profile.actual");
            assert_eq!(report.input_tokens, Some(10));
            assert_eq!(report.cache_read_input_tokens, Some(80));
            RECORDED.fetch_add(1, Ordering::SeqCst);
            Some(StreamEvent::MeteredCost(Some(1000)))
        })
    };
    let usage = || {
        Some(StreamEvent::TokenUsage {
            input_tokens: Some(10),
            output_tokens: Some(2),
            cache_read_input_tokens: Some(80),
            cache_creation_input_tokens: Some(7),
        })
    };
    let (tx, mut rx) = mpsc::channel(3);
    finish_response(
        &tx,
        Some(record),
        "profile.actual".into(),
        usage(),
        Some("stop".into()),
    )
    .await;
    assert_eq!(RECORDED.load(Ordering::SeqCst), 1);
    assert!(matches!(
        rx.try_recv().unwrap(),
        Ok(StreamEvent::MeteredCost(Some(1000)))
    ));
    assert!(matches!(
        rx.try_recv().unwrap(),
        Ok(StreamEvent::TokenUsage { .. })
    ));
    assert!(matches!(
        rx.try_recv().unwrap(),
        Ok(StreamEvent::MessageEnd { .. })
    ));
    drop(rx);
    finish_response(&tx, Some(record), "profile.actual".into(), usage(), None).await;
    finish_response(&tx, Some(record), "rejected".into(), None, None).await;
    assert_eq!(RECORDED.load(Ordering::SeqCst), 2);
}

#[cfg(feature = "aws-sdk")]
#[test]
fn bedrock_metadata_preserves_disjoint_cache_usage() {
    for (read, write) in [
        (Some(400), Some(200)),
        (Some(0), Some(0)),
        (None, None),
        (Some(-1), Some(-2)),
    ] {
        let usage = aws_sdk_bedrockruntime::types::TokenUsage::builder()
            .input_tokens(100)
            .output_tokens(20)
            .total_tokens(120)
            .set_cache_read_input_tokens(read)
            .set_cache_write_input_tokens(write)
            .build()
            .unwrap();
        let StreamEvent::TokenUsage {
            input_tokens,
            output_tokens,
            cache_read_input_tokens,
            cache_creation_input_tokens,
        } = bedrock_token_usage(&usage)
        else {
            panic!("expected token usage");
        };
        assert_eq!(input_tokens, Some(100));
        assert_eq!(output_tokens, Some(20));
        assert_eq!(
            cache_read_input_tokens,
            read.and_then(|v| u64::try_from(v).ok())
        );
        assert_eq!(
            cache_creation_input_tokens,
            write.and_then(|v| u64::try_from(v).ok())
        );
    }
}

#[cfg(feature = "aws-sdk")]
#[test]
fn bedrock_tool_schema_removes_top_level_combinators() {
    let schema = json!({
        "oneOf": [
            {"type": "object", "properties": {"action": {"const": "list"}}},
            {"type": "object", "properties": {"query": {"type": "string"}}}
        ],
        "allOf": [
            {"type": "object", "properties": {"category": {"type": "string"}}, "required": ["category"]}
        ]
    });

    let normalized = BedrockProvider::bedrock_input_schema(&schema);
    for keyword in ["oneOf", "anyOf", "allOf"] {
        assert!(normalized.get(keyword).is_none(), "removed {keyword}");
    }
    assert_eq!(normalized["type"], "object");
    assert!(normalized["properties"]["action"].is_object());
    assert!(normalized["properties"]["query"].is_object());
    assert!(normalized["properties"]["category"].is_object());
    assert_eq!(normalized["required"], json!(["category"]));
}
