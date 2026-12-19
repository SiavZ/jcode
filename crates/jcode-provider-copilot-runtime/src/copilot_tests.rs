// Purpose: Construct shared synthetic providers and exercise metadata restoration, model switching and failed refresh.
// Invariants: Retain pinned model state and the last catalog on failure and reject unsupported streaming before HTTP.
// Outbound module/file tree:
// crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot_metadata.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/effort.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/messages.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/effort.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/messages.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// └── crates/jcode-provider-copilot-runtime/src/lib.rs
use super::*;

fn make_msg(role: Role, blocks: Vec<ContentBlock>) -> ChatMessage {
    ChatMessage {
        role,
        content: blocks.into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

fn make_metadata_provider() -> CopilotApiProvider {
    let provider = make_test_provider(vec!["gpt-6.1-sol".into(), "claude-sonnet-5.5".into()]);
    let models: Vec<copilot_auth::CopilotModelInfo> = serde_json::from_value(json!([
        {
            "id": "gpt-6.1-sol",
            "supported_endpoints": ["/responses"],
            "capabilities": {
                "limits": {"max_context_window_tokens": 400000, "max_prompt_tokens": 272000, "max_output_tokens": 128000},
                "supports": {"reasoning_effort": ["none", "low", "medium", "high", "xhigh", "max"], "vision": true, "tool_calls": true, "parallel_tool_calls": true, "streaming": true}
            }
        },
        {
            "id": "claude-sonnet-5.5",
            "supported_endpoints": ["/chat/completions"],
            "capabilities": {
                "limits": {"max_context_window_tokens": 328000, "max_prompt_tokens": 200000, "max_output_tokens": 128000},
                "supports": {"reasoning_effort": ["low", "medium", "high", "xhigh", "max"], "vision": true, "tool_calls": true, "streaming": true}
            }
        }
    ])).unwrap();
    provider.install_model_metadata(
        models
            .iter()
            .map(|model| (model.id.clone(), model.metadata()))
            .collect(),
    );
    provider.set_model("gpt-6.1-sol").unwrap();
    provider
}

#[test]
fn should_use_enterprise_catalog_context_window() {
    let provider = make_metadata_provider();
    assert_eq!(provider.context_window(), 400_000);
}

#[test]
fn should_budget_prompt_below_total_context_window() {
    let provider = make_metadata_provider();
    assert_eq!(provider.input_token_limit(), 272_000);
}

#[test]
fn should_use_enterprise_catalog_output_limit() {
    let provider = make_metadata_provider();
    assert_eq!(provider.max_output_tokens_for("gpt-6.1-sol"), 128_000);
}

#[test]
fn should_expose_only_advertised_claude_reasoning_levels() {
    let provider = make_metadata_provider();
    provider.set_model("claude-sonnet-5.5").unwrap();
    assert_eq!(
        provider.available_efforts(),
        vec!["low", "medium", "high", "xhigh", "max"]
    );
}

#[test]
fn should_change_prompt_budget_when_model_changes() {
    let provider = make_metadata_provider();
    provider.set_model("claude-sonnet-5.5").unwrap();
    assert_eq!(provider.input_token_limit(), 200_000);
}

#[test]
fn should_support_images_advertised_by_catalog() {
    let provider = make_metadata_provider();
    assert!(provider.supports_image_input());
}

#[test]
fn should_preserve_metadata_in_fork() {
    let provider = make_metadata_provider();
    assert_eq!(
        provider.fork().model_metadata("gpt-6.1-sol"),
        provider.model_metadata("gpt-6.1-sol")
    );
}

#[test]
fn should_restore_metadata_from_serialized_catalog() {
    let provider = make_metadata_provider();
    let metadata = provider.model_metadata.read().unwrap().clone();
    let catalog = PersistedCatalog {
        models: provider.available_models_display(),
        fetched_at_rfc3339: Utc::now().to_rfc3339(),
        model_metadata: metadata.clone(),
    };
    let restored: PersistedCatalog =
        serde_json::from_slice(&serde_json::to_vec(&catalog).unwrap()).unwrap();
    let restored_provider = make_test_provider(restored.models);
    restored_provider.install_model_metadata(restored.model_metadata);
    assert_eq!(
        restored_provider.model_metadata("gpt-6.1-sol"),
        metadata.get("gpt-6.1-sol").cloned()
    );
}

#[test]
fn should_include_image_data_in_native_chat_payload() {
    let messages = vec![make_msg(
        Role::User,
        vec![ContentBlock::Image {
            media_type: "image/png".into(),
            data: "aW1hZ2U=".into(),
        }],
    )];
    assert_eq!(
        CopilotApiProvider::build_messages("", &messages)[0]["content"][0]["image_url"]["url"],
        "data:image/png;base64,aW1hZ2U="
    );
}
pub(super) fn make_test_provider(fetched: Vec<String>) -> CopilotApiProvider {
    CopilotApiProvider {
        client: jcode_base::provider::shared_http_client(),
        endpoints: copilot_auth::CopilotEndpoints::from_enterprise_url(None).unwrap(),
        model: Arc::new(RwLock::new(DEFAULT_MODEL.to_string())),
        model_selected: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        github_token: "test-token".to_string(),
        bearer_token: Arc::new(tokio::sync::RwLock::new(None)),
        fetched_models: Arc::new(RwLock::new(fetched)),
        catalog_source: Arc::new(RwLock::new(CatalogSource::Live)),
        session_id: "test-session".to_string(),
        machine_id: "test-machine".to_string(),
        init_ready: Arc::new(tokio::sync::Notify::new()),
        init_done: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        premium_mode: Arc::new(std::sync::atomic::AtomicU8::new(0)),
        user_turn_count: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        reasoning_effort: Arc::new(RwLock::new(None)),
        model_efforts: Arc::new(RwLock::new(Default::default())),
        model_endpoints: Arc::new(RwLock::new(Default::default())),
        model_metadata: Arc::new(RwLock::new(Default::default())),
        created_at: std::time::Instant::now(),
    }
}

#[test]
fn should_reject_unsupported_none_effort_for_claude() {
    let provider = make_metadata_provider();
    provider.set_model("claude-sonnet-5.5").unwrap();
    assert!(provider.set_reasoning_effort("none").is_err());
}

#[test]
fn should_clear_unsupported_effort_when_switching_models() {
    let provider = make_metadata_provider();
    provider.set_reasoning_effort("none").unwrap();
    provider.set_model("claude-sonnet-5.5").unwrap();
    assert_ne!(provider.reasoning_effort(), Some("none".into()));
}

#[tokio::test]
async fn should_reject_non_streaming_model_before_network_request() {
    let provider = make_metadata_provider();
    let mut metadata = provider.model_metadata.read().unwrap().clone();
    metadata.get_mut("gpt-6.1-sol").unwrap().supports_streaming = Some(false);
    provider.install_model_metadata(metadata);

    assert!(matches!(
        provider.complete(&[], &[], "", None).await,
        Err(error) if error.to_string().contains("does not support streaming")
    ));
}

#[path = "copilot_tests/effort.rs"]
mod effort;
#[path = "copilot_tests/messages.rs"]
mod messages;
#[path = "copilot_tests/routing_tests.rs"]
mod routing_tests;

#[test]
fn available_models_display_returns_fetched_when_populated() {
    let fetched = vec![
        "claude-opus-4.6".to_string(),
        "claude-sonnet-4.6".to_string(),
        "gpt-5.3-codex".to_string(),
        "gemini-3-pro-preview".to_string(),
    ];
    let provider = make_test_provider(fetched.clone());
    let display = provider.available_models_display();
    assert_eq!(display, fetched);
}

#[test]
fn available_models_display_returns_fallback_when_empty() {
    let provider = make_test_provider(Vec::new());
    let display = provider.available_models_display();
    let expected: Vec<String> = FALLBACK_MODELS.iter().map(|m| m.to_string()).collect();
    assert_eq!(display, expected);
}

#[test]
fn available_models_static_always_returns_fallback() {
    let fetched = vec!["claude-opus-4.6".to_string(), "gpt-5.3-codex".to_string()];
    let provider = make_test_provider(fetched);
    let static_models = provider.available_models();
    let expected: Vec<&str> = FALLBACK_MODELS.to_vec();
    assert_eq!(static_models, expected);
}

#[test]
fn set_model_accepts_any_model_id() {
    let provider = make_test_provider(Vec::new());
    assert!(provider.set_model("claude-opus-4.6").is_ok());
    assert_eq!(provider.model(), "claude-opus-4.6");

    assert!(provider.set_model("some-new-model-2026").is_ok());
    assert_eq!(provider.model(), "some-new-model-2026");
}

#[test]
fn set_model_rejects_empty() {
    let provider = make_test_provider(Vec::new());
    assert!(provider.set_model("").is_err());
    assert!(provider.set_model("   ").is_err());
}

#[test]
fn has_credentials_returns_bool() {
    let _ = CopilotApiProvider::has_credentials();
}

#[test]
fn fork_preserves_fetched_models() {
    let fetched = vec!["model-a".to_string(), "model-b".to_string()];
    let provider = make_test_provider(fetched.clone());
    let forked = provider.fork();
    assert_eq!(forked.available_models_display(), fetched);
}

#[test]
fn forced_refresh_with_pinned_model_reports_failure_and_keeps_cache() {
    let _lock = jcode_base::storage::lock_test_env();
    let previous = jcode_env::var_os("JCODE_COPILOT_MODEL");
    // SAFETY: all environment-mutating provider tests use lock_test_env.
    jcode_env::set_var("JCODE_COPILOT_MODEL", "pinned-model");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runtime.block_on(async {
        let mut provider = make_test_provider(vec!["cached-model".into()]);
        provider.set_model("pinned-model").unwrap();
        // No request can leave the machine. Discovery fails through this
        // closed local proxy instead of using real credentials or the network.
        provider.client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:1").unwrap())
            .timeout(std::time::Duration::from_millis(500))
            .build()
            .unwrap();
        *provider.bearer_token.write().await = Some(copilot_auth::CopilotApiToken {
            token: "synthetic-test-token".into(),
            expires_at: Utc::now().timestamp() + 3600,
        });
        let result = provider.refresh_model_catalog().await;
        assert_eq!(provider.model(), "pinned-model");
        assert_eq!(provider.available_models_display(), vec!["cached-model"]);
        result
    });
    match previous {
        Some(value) => jcode_env::set_var("JCODE_COPILOT_MODEL", value),
        None => jcode_env::remove_var("JCODE_COPILOT_MODEL"),
    }
    assert!(
        result.is_err(),
        "pinned models and startup grace must not skip forced discovery"
    );
}
