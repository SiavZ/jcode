// Purpose: Verify Azure and Cerebras auth-change hints apply runtime models and catalog identity without a completion request.
// Invariants: Typed auth events control the user-visible catalog identity and an OpenAI-compatible hint selects its runtime profile.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control_tests/provider_hints.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn notify_auth_changed_with_azure_hint_applies_runtime_model_without_completion() {
    let _guard = EnvGuard::save(&[
        "AZURE_OPENAI_ENDPOINT",
        "AZURE_OPENAI_MODEL",
        "AZURE_OPENAI_API_KEY",
        "AZURE_OPENAI_USE_ENTRA",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_AUTH_HEADER",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ]);
    crate::env::set_var("AZURE_OPENAI_ENDPOINT", "https://example.openai.azure.com");
    crate::env::set_var("AZURE_OPENAI_MODEL", "azure-deployment");
    crate::env::set_var("AZURE_OPENAI_API_KEY", "test-key");
    crate::env::set_var("AZURE_OPENAI_USE_ENTRA", "0");

    crate::bus::reset_models_updated_publish_state_for_tests();
    let provider = Arc::new(AuthChangeMockProvider::new());
    let state = Arc::clone(&provider.state);
    let provider: Arc<dyn Provider> = provider;
    let registry = Registry::empty();
    let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), registry)));
    let session_id = { agent.lock().await.session_id().to_string() };
    let sessions: SessionAgents =
        Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([("test-session".to_string(), Arc::clone(&agent))]),
        ));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    handle_notify_auth_changed(
        44,
        Some("Azure OpenAI".to_string()),
        None,
        false,
        &provider,
        &provider,
        &sessions,
        session_id.as_str(),
        &agent,
        &client_event_tx,
    )
    .await;

    let mut saw_done = false;
    let mut saw_models = None;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, client_event_rx.recv())
            .await
            .expect("receive server event before timeout");
        match event.expect("channel open") {
            ServerEvent::Done { id } => {
                assert_eq!(id, 44);
                saw_done = true;
            }
            ServerEvent::AvailableModelsUpdated {
                provider_model,
                available_models,
                ..
            } => {
                saw_models = Some((provider_model, available_models));
                break;
            }
            _ => {}
        }
    }

    assert!(saw_done, "expected immediate Done ack");
    let (provider_model, available_models) = saw_models.expect("expected model refresh event");
    assert_eq!(provider_model.as_deref(), Some("azure-deployment"));
    assert!(
        available_models
            .iter()
            .any(|model| model == "azure-deployment")
    );
    assert_eq!(
        jcode_env::var("JCODE_RUNTIME_PROVIDER").as_deref(),
        Ok("azure-openai")
    );
    assert_eq!(
        jcode_env::var("JCODE_ACTIVE_PROVIDER").as_deref(),
        Ok("openrouter")
    );
    assert_eq!(
        state.complete_calls.load(Ordering::SeqCst),
        0,
        "auth refresh must not issue a completion with the old prompt/model"
    );
}

#[test]
fn cerebras_auth_hint_applies_openai_compatible_runtime_profile() {
    let _guard = EnvGuard::save(&[
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_AUTH_HEADER",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ]);

    let request =
        crate::auth::lifecycle::AuthActivationRequest::new(Some("Cerebras".to_string()), None);
    assert_eq!(request.provider_id().as_deref(), Some("cerebras"));

    let activation = crate::auth::lifecycle::activate_auth_change(&request);
    let default_model = activation.activated_model.as_deref();
    assert_eq!(default_model, Some("gpt-oss-120b"));
    assert_eq!(
        jcode_env::var("JCODE_RUNTIME_PROVIDER").as_deref(),
        Ok("openai-compatible")
    );
    assert_eq!(
        jcode_env::var("JCODE_ACTIVE_PROVIDER").as_deref(),
        Ok("openrouter")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_BASE").as_deref(),
        Ok("https://api.cerebras.ai/v1")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME").as_deref(),
        Ok("CEREBRAS_API_KEY")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_ENV_FILE").as_deref(),
        Ok("cerebras.env")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_CACHE_NAMESPACE").as_deref(),
        Ok("cerebras")
    );
    assert_eq!(
        activation.model_switch_request("mock-auth", "llama3.1-8b"),
        "cerebras:llama3.1-8b"
    );
}

#[tokio::test]
async fn notify_auth_changed_typed_cerebras_event_controls_user_visible_catalog_identity() {
    let _guard = EnvGuard::save(&[
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_AUTH_HEADER",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ]);

    crate::bus::reset_models_updated_publish_state_for_tests();
    let provider = Arc::new(AuthChangeMockProvider::new());
    let provider: Arc<dyn Provider> = provider;
    let registry = Registry::empty();
    let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), registry)));
    let session_id = { agent.lock().await.session_id().to_string() };
    let sessions: SessionAgents =
        Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([("test-session".to_string(), Arc::clone(&agent))]),
        ));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    let mut auth = crate::protocol::AuthChanged::new("cerebras");
    auth.credential_source = Some(crate::protocol::AuthCredentialSource::ApiKeyFile);
    auth.auth_method = Some(crate::protocol::AuthMethod::RemoteTuiPasteApiKey);
    auth.expected_runtime = Some(crate::protocol::RuntimeProviderKey::new(
        "openai-compatible",
    ));
    auth.expected_catalog_namespace = Some(crate::protocol::CatalogNamespace::new("cerebras"));

    handle_notify_auth_changed(
        45,
        Some("openai".to_string()),
        Some(auth),
        false,
        &provider,
        &provider,
        &sessions,
        session_id.as_str(),
        &agent,
        &client_event_tx,
    )
    .await;

    assert!(matches!(
        client_event_rx.recv().await,
        Some(ServerEvent::Done { id: 45 })
    ));

    let final_message = recv_final_catalog_notification(&mut client_event_rx).await;

    assert!(
        final_message.contains("Cerebras catalog changed"),
        "typed auth event should control user-visible provider label, got: {}",
        final_message
    );
    assert!(
        !final_message.contains("OpenAI catalog changed"),
        "stale legacy provider identity leaked into user-visible auth message: {}",
        final_message
    );
    assert!(
        final_message.contains("some routes missing"),
        "typed auth event should warn when matching provider routes are missing: {}",
        final_message
    );
    assert_eq!(final_message.lines().count(), 2);
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_CACHE_NAMESPACE").as_deref(),
        Ok("cerebras")
    );
}
