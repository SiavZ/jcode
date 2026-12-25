// Purpose: Verify model refresh and auth-change notifications publish available-model updates and credential changes to every session.
// Invariants: One-shot auth changes refresh idle sessions now and busy sessions once idle, and never switch any session's model.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control_tests/broadcast.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/bus.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn refresh_models_emits_available_models_updated_after_prefetch() {
    crate::bus::reset_models_updated_publish_state_for_tests();
    let provider: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
    let registry = Registry::empty();
    let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), registry)));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    handle_refresh_models(7, &provider, &agent, &client_event_tx).await;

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
                assert_eq!(id, 7);
                saw_done = true;
            }
            ServerEvent::AvailableModelsUpdated {
                provider_name,
                provider_model,
                available_models,
                available_model_routes,
            } => {
                saw_models = Some((
                    provider_name,
                    provider_model,
                    available_models,
                    available_model_routes,
                ));
                break;
            }
            _ => {}
        }
    }

    assert!(saw_done, "expected immediate Done ack");
    let (provider_name, provider_model, available_models, available_model_routes) =
        saw_models.expect("expected AvailableModelsUpdated event");
    assert_eq!(provider_name.as_deref(), Some("mock-auth"));
    assert_eq!(provider_model.as_deref(), Some("logged-out-model"));
    assert_eq!(available_models, vec!["logged-out-model".to_string()]);
    assert!(available_model_routes.iter().any(|route| {
        route.model == "logged-out-model"
            && route.provider == "MockAuth"
            && route.api_method == "mock-auth"
    }));
}

#[tokio::test]
async fn notify_auth_changed_broadcasts_credentials_changed_to_all_sessions() {
    let _guard = EnvGuard::save(&[]);
    crate::bus::reset_models_updated_publish_state_for_tests();
    // Subscribe before the request: every connected client's bus forwarder
    // turns this into ServerEvent::CredentialsChanged (client_lifecycle.rs).
    let mut bus_rx = crate::bus::Bus::global().subscribe();
    let provider: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
    let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), Registry::empty())));
    let session_id = { agent.lock().await.session_id().to_string() };
    let sessions: SessionAgents =
        Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([("test-session".to_string(), Arc::clone(&agent))]),
        ));
    let (client_event_tx, _client_event_rx) = mpsc::unbounded_channel();

    handle_notify_auth_changed(
        7,
        Some("anthropic".to_string()),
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

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, bus_rx.recv())
            .await
            .expect("CredentialsChanged must be published after an auth change");
        if let Ok(crate::bus::BusEvent::CredentialsChanged { .. }) = event {
            break;
        }
    }
}

/// The one-shot path (`jcode login` on a fresh socket) has no requesting
/// session. It must still refresh every idle session now and every busy one
/// once idle, and must not auto-switch any session's model.
#[tokio::test]
async fn one_shot_auth_change_refreshes_every_session_without_model_switch() {
    let _guard = EnvGuard::save(&[]);
    crate::bus::reset_models_updated_publish_state_for_tests();
    let template: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
    let idle_provider = Arc::new(AuthChangeMockProvider::new());
    let idle_state = Arc::clone(&idle_provider.state);
    *idle_state.selected_model.write().unwrap() = Some("pinned-model".to_string());
    let busy_provider = Arc::new(AuthChangeMockProvider::new());
    let busy_state = Arc::clone(&busy_provider.state);
    let idle_agent = Arc::new(Mutex::new(Agent::new(idle_provider, Registry::empty())));
    let busy_agent = Arc::new(Mutex::new(Agent::new(busy_provider, Registry::empty())));
    let busy_guard = busy_agent.lock().await;
    let sessions: SessionAgents = Arc::new(
        crate::server::session_manager::SessionManager::from_agents(HashMap::from([
            ("idle".to_string(), Arc::clone(&idle_agent)),
            ("busy".to_string(), Arc::clone(&busy_agent)),
        ])),
    );
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    handle_notify_auth_changed_process_wide(
        11,
        Some("claude".to_string()),
        None,
        &template,
        &sessions,
        &client_event_tx,
    )
    .await;

    assert!(matches!(
        client_event_rx.try_recv(),
        Ok(ServerEvent::Done { id: 11 })
    ));
    assert!(
        *idle_state.logged_in.read().unwrap(),
        "idle session refreshed"
    );
    assert_eq!(
        idle_state.selected_model.read().unwrap().as_deref(),
        Some("pinned-model"),
        "one-shot notice must not switch a session's model"
    );
    assert!(!*busy_state.logged_in.read().unwrap());
    drop(busy_guard);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    while !*busy_state.logged_in.read().unwrap() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "busy session was not refreshed once idle"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

/// Only the asking client gets the reply. The session's other clients follow
/// from the catalog, so a change must announce one; re-applying must not.
#[tokio::test]
async fn a_model_change_announces_the_catalog_to_the_other_clients() {
    let _guard = EnvGuard::save(&[]);
    let provider: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
    let mut agent = Agent::new(provider, Registry::empty());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut bus = crate::bus::Bus::global().subscribe();
    for announced in [true, false] {
        super::super::apply_set_model(1, "vendor/other".into(), &mut agent, &tx);
        let reply = rx.recv().await;
        assert!(
            matches!(&reply, Some(ServerEvent::ModelChanged { model, error: None, .. }) if model == "vendor/other"),
            "{reply:?}"
        );
        let updated = std::iter::from_fn(|| bus.try_recv().ok())
            .any(|event| matches!(event, crate::bus::BusEvent::ModelsUpdated));
        assert_eq!(updated, announced);
    }
}
