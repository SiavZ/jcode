// Purpose: Verify auth-change refreshes emit model updates after provider work, finish without a debounce tail and defer busy sessions until idle.
// Invariants: A newer auth refresh supersedes an older refresh's final completion for the same session.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control_tests/refresh_order.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/bus.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn notify_auth_changed_emits_available_models_updated_after_provider_update() {
    let _guard = EnvGuard::save(&[]);
    crate::bus::reset_models_updated_publish_state_for_tests();
    let provider: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
    let registry = Registry::empty();
    let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), registry)));
    let session_id = { agent.lock().await.session_id().to_string() };
    let sessions: SessionAgents =
        Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([("test-session".to_string(), Arc::clone(&agent))]),
        ));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    handle_notify_auth_changed(
        42,
        None,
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
                assert_eq!(id, 42);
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
    assert_eq!(provider_model.as_deref(), Some("logged-in-model"));
    assert_eq!(
        available_models,
        vec!["logged-in-model".to_string(), "second-model".to_string()]
    );
    assert!(available_model_routes.iter().any(|route| {
        route.model == "logged-in-model"
            && route.provider == "MockAuth"
            && route.api_method == "mock-auth"
    }));

    let final_message = recv_final_catalog_notification(&mut client_event_rx).await;
    assert_eq!(final_message.lines().count(), 2);
    assert!(final_message.contains("catalog changed"));
    assert!(final_message.contains("models +2/-1"));
    assert!(final_message.contains("routes +2/-1/~0"));
    assert!(final_message.contains("**Model ready:** `logged-in-model`"));
    assert!(final_message.contains("Use `/model`"));
}

#[tokio::test]
async fn notify_auth_changed_finishes_when_provider_work_finishes_without_debounce_tail() {
    let _guard = EnvGuard::save(&[]);
    crate::bus::reset_models_updated_publish_state_for_tests();
    let provider_impl = AuthChangeMockProvider::new();
    provider_impl
        .state
        .auth_refresh_delay_ms
        .store(80, Ordering::Release);
    let provider: Arc<dyn Provider> = Arc::new(provider_impl);
    let registry = Registry::empty();
    let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), registry)));
    let session_id = { agent.lock().await.session_id().to_string() };
    let sessions: SessionAgents =
        Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([("timed-session".to_string(), Arc::clone(&agent))]),
        ));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    let started = std::time::Instant::now();
    handle_notify_auth_changed(
        420,
        None,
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

    let final_message = recv_final_catalog_notification(&mut client_event_rx).await;
    let elapsed = started.elapsed();

    assert!(
        elapsed >= std::time::Duration::from_millis(70),
        "refresh completed before provider work: {elapsed:?}"
    );
    assert!(
        elapsed < std::time::Duration::from_millis(300),
        "refresh retained an avoidable debounce tail: {elapsed:?}"
    );
    assert_eq!(final_message.lines().count(), 2);
    assert!(final_message.contains("logged-in-model"));
}

#[tokio::test]
async fn newer_auth_refresh_supersedes_older_final_completion_for_the_same_session() {
    let _guard = EnvGuard::save(&[]);
    crate::bus::reset_models_updated_publish_state_for_tests();
    let provider_impl = AuthChangeMockProvider::new();
    provider_impl
        .state
        .auth_refresh_delay_ms
        .store(80, Ordering::Release);
    let provider: Arc<dyn Provider> = Arc::new(provider_impl);
    let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), Registry::empty())));
    let session_id = { agent.lock().await.session_id().to_string() };
    let sessions: SessionAgents =
        Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([("overlap-session".to_string(), Arc::clone(&agent))]),
        ));
    let (first_tx, mut first_rx) = mpsc::unbounded_channel();
    let (second_tx, mut second_rx) = mpsc::unbounded_channel();

    handle_notify_auth_changed(
        421,
        None,
        None,
        false,
        &provider,
        &provider,
        &sessions,
        session_id.as_str(),
        &agent,
        &first_tx,
    )
    .await;
    handle_notify_auth_changed(
        422,
        None,
        None,
        false,
        &provider,
        &provider,
        &sessions,
        session_id.as_str(),
        &agent,
        &second_tx,
    )
    .await;

    let final_message = recv_final_catalog_notification(&mut second_rx).await;
    assert!(final_message.contains("logged-in-model"));
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    while let Ok(event) = first_rx.try_recv() {
        assert!(
            !matches!(
                event,
                ServerEvent::Notification {
                    notification_type: NotificationType::Message { scope: Some(scope), .. },
                    ..
                } if scope == "catalog_activity"
            ),
            "superseded refresh emitted a second final catalog notification"
        );
    }
}

#[tokio::test]
async fn notify_auth_changed_defers_busy_session_refresh_until_idle() {
    let _guard = EnvGuard::save(&[]);
    crate::bus::reset_models_updated_publish_state_for_tests();
    let current_provider: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
    let busy_provider = Arc::new(AuthChangeMockProvider::new());
    let busy_state = Arc::clone(&busy_provider.state);
    let busy_provider: Arc<dyn Provider> = busy_provider;
    let registry = Registry::empty();
    let current_agent = Arc::new(Mutex::new(Agent::new(
        Arc::clone(&current_provider),
        registry.clone(),
    )));
    let current_session_id = { current_agent.lock().await.session_id().to_string() };
    let busy_agent = Arc::new(Mutex::new(Agent::new(busy_provider, registry)));
    let busy_guard = busy_agent.lock().await;
    let sessions: SessionAgents =
        Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([("busy-session".to_string(), Arc::clone(&busy_agent))]),
        ));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    handle_notify_auth_changed(
        43,
        None,
        None,
        false,
        &current_provider,
        &current_provider,
        &sessions,
        current_session_id.as_str(),
        &current_agent,
        &client_event_tx,
    )
    .await;

    assert!(
        matches!(
            client_event_rx.recv().await,
            Some(ServerEvent::Done { id: 43 })
        ),
        "expected immediate Done ack before waiting for the busy session"
    );
    assert!(
        !*busy_state.logged_in.read().unwrap(),
        "busy session provider should not refresh until its agent lock is released"
    );

    drop(busy_guard);

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if *busy_state.logged_in.read().unwrap() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    panic!("busy session provider was not refreshed after it became idle");
}
