use super::*;
use std::sync::RwLock;

struct PolicyProvider {
    model: RwLock<String>,
    policy: RwLock<Option<bool>>,
}
#[async_trait::async_trait]
impl Provider for PolicyProvider {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<crate::provider::EventStream> {
        anyhow::bail!("control must not infer")
    }
    fn name(&self) -> &str {
        "OpenAI"
    }
    fn model(&self) -> String {
        self.model.read().unwrap().clone()
    }
    fn credential_mode(&self) -> jcode_provider_core::CredentialMode {
        jcode_provider_core::CredentialMode::ApiKey
    }
    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(jcode_provider_core::ResolvedCredential::ApiKey)
    }
    fn account_failover(&self) -> Option<bool> {
        *self.policy.read().unwrap()
    }
    fn set_account_failover(&self, enabled: Option<bool>) {
        *self.policy.write().unwrap() = enabled;
    }
    fn set_model(&self, model: &str) -> anyhow::Result<()> {
        *self.model.write().unwrap() = model
            .split_once(':')
            .map_or(model, |(_, model)| model)
            .into();
        Ok(())
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            model: RwLock::new(self.model()),
            policy: RwLock::new(self.account_failover()),
        })
    }
}
async fn fixture() -> (Arc<Mutex<Agent>>, Arc<PolicyProvider>) {
    let provider = Arc::new(PolicyProvider {
        model: RwLock::new("gpt-5.4".into()),
        policy: RwLock::new(None),
    });
    let registry = crate::tool::Registry::new(provider.clone()).await;
    let mut session = crate::session::Session::create(None, None);
    session.provider_session_id = Some("keep-api-conversation".into());
    session.route_api_method = Some("openai-api".into());
    (
        Arc::new(Mutex::new(Agent::new_with_session(
            provider.clone(),
            registry,
            session,
            None,
        ))),
        provider,
    )
}

#[tokio::test]
async fn busy_window_policy_is_deferred_persisted_and_acknowledged_without_inference() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (agent, provider) = fixture().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let held = agent.lock().await;
    let id = held.session_id().to_string();
    let conversation = held.session_for_split().provider_session_id.clone();
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        handle_window_account_failover(12, &["off".into()], &agent, &tx),
    )
    .await
    .unwrap();
    assert!(rx.try_recv().is_err());
    assert_eq!(provider.account_failover(), None);
    drop(held);
    let response = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(response, ServerEvent::RuntimeCommandResult { id:12, data, .. } if data["policy_changed"] == true && data["account_window"]["account_failover"] == false && data["account_window"]["account_failover_enabled"] == false)
    );
    assert_eq!(
        crate::session::Session::load(&id).unwrap().account_failover,
        Some(false)
    );
    let held = agent.lock().await;
    assert_eq!(held.session_for_split().provider_session_id, conversation);
    assert_eq!(
        provider.active_resolved_credential(),
        Some(jcode_provider_core::ResolvedCredential::ApiKey)
    );
    assert_eq!(provider.model(), "gpt-5.4");
    drop(held);
    for (action, expected) in [("on", Some(true)), ("default", None), ("status", None)] {
        handle_window_account_failover(13, &[action.into()], &agent, &tx).await;
        let response = rx.recv().await.unwrap();
        assert!(matches!(response, ServerEvent::RuntimeCommandResult { .. }));
        assert_eq!(
            crate::session::Session::load(&id).unwrap().account_failover,
            expected
        );
        assert_eq!(provider.account_failover(), expected);
    }
}

#[tokio::test]
async fn cancelled_and_invalid_policy_requests_do_not_change_the_window() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (agent, provider) = fixture().await;
    let held = agent.lock().await;
    let (tx, rx) = mpsc::unbounded_channel();
    handle_window_account_failover(20, &["off".into()], &agent, &tx).await;
    drop(rx);
    drop(held);
    // The following enrolled operation waits behind the cancelled FIFO entry.
    let (tx, mut rx) = mpsc::unbounded_channel();
    handle_window_account_failover(21, &["not-a-policy".into()], &agent, &tx).await;
    let response = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(response, ServerEvent::Error { id: 21, .. }));
    assert_eq!(provider.account_failover(), None);
    assert_eq!(
        agent.lock().await.session_for_split().account_failover,
        None
    );
}

#[tokio::test]
async fn automatic_set_route_rechecks_window_policy_after_waiting_but_manual_choice_still_works() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    crate::auth::account_pool::AccountPool {
        members: vec!["openai-api".into()],
        ..Default::default()
    }
    .save()
    .unwrap();
    for (initial, changed, automatic, allowed) in [
        (Some(true), Some(false), true, false),
        (Some(false), Some(true), true, true),
        (Some(false), Some(false), false, true),
    ] {
        let (agent, provider) = fixture().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut held = agent.lock().await;
        held.set_account_failover(initial).unwrap();
        let selection = RouteSelection {
            model: "gpt-5.4-mini".into(),
            runtime_key: jcode_provider_core::RuntimeKey::OpenAIApiKey,
            api_method: "openai-api".into(),
            provider_label: "display-label-is-not-authority".into(),
            detail: String::new(),
        };
        super::super::routes::handle_set_route(31, selection, automatic, &agent, &tx).await;
        assert!(rx.try_recv().is_err());
        held.set_account_failover(changed).unwrap();
        drop(held);
        let response = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(
                response,
                ServerEvent::ModelChanged {
                    id: 31,
                    error: None,
                    ..
                }
            ) == allowed,
            "{response:?}"
        );
        assert_eq!(
            provider.model(),
            if allowed { "gpt-5.4-mini" } else { "gpt-5.4" }
        );
        assert_eq!(
            agent.lock().await.session_for_split().account_failover,
            changed
        );
    }
}

#[tokio::test]
async fn window_policy_survives_actual_split_transfer_fork_and_agent_resume() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (agent, provider) = fixture().await;
    let mut held = agent.lock().await;
    held.set_account_failover(Some(false)).unwrap();
    let parent = held.session_for_split().clone();
    let split = crate::server::session_transfer_snapshot::clone_split_session(&parent.id, None)
        .unwrap()
        .0;
    let transfer = crate::server::session_transfer_snapshot::create_transfer_child_session(
        &parent.id, &parent, None,
    )
    .unwrap()
    .0;
    let fork = crate::server::session_transfer_snapshot::fork_session(&parent.id, None)
        .unwrap()
        .0;
    for id in [&split, &transfer, &fork] {
        let saved = crate::session::Session::load(id).unwrap();
        assert_eq!(saved.account_failover, Some(false));
        let child_provider = provider.fork();
        child_provider.set_account_failover(Some(true));
        let registry = crate::tool::Registry::new(child_provider.clone()).await;
        let child = Agent::new_with_session(child_provider.clone(), registry, saved, None);
        assert_eq!(child_provider.account_failover(), Some(false));
        assert_eq!(child.session_for_split().account_failover, Some(false));
    }
}
