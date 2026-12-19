// Purpose: Verify account switches and auth-change notifications clear only the selected login failure and rebind pinned sessions to the target account.
// Invariants: A busy agent still gets its selected login failure cleared, and identity acknowledgments and cross-provider catalogs follow the target OAuth account.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control_tests/account_switch.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn account_switch_clears_only_selected_login_failure_even_when_agent_is_busy() {
    let _guard = EnvGuard::save(&[]);
    let previous_claude = crate::auth::claude::get_active_account_override();
    let previous_openai = crate::auth::codex::get_active_account_override();
    let target = "switch-failure-target";
    let other = "switch-failure-other";
    for (kind, provider_id) in [("anthropic", "claude"), ("openai", "openai")] {
        crate::auth::claude::set_active_account_override(Some(target.to_string()));
        crate::auth::codex::set_active_account_override(Some(target.to_string()));
        for id in ["claude", "openai"] {
            crate::provider::record_provider_unavailable_for_account(id, "old credential rejected");
        }
        crate::auth::claude::set_active_account_override(Some(other.to_string()));
        crate::auth::codex::set_active_account_override(Some(other.to_string()));
        crate::provider::record_provider_unavailable_for_account(
            provider_id,
            "other login rejected",
        );

        let provider: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
        let agent = Arc::new(Mutex::new(Agent::new(provider, Registry::empty())));
        let busy = agent.lock().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        spawn_account_switch_refresh(71, kind, Some(target.to_string()), Arc::clone(&agent), tx);
        assert!(crate::provider::provider_unavailability_detail_for_account(provider_id).is_some());
        crate::auth::claude::set_active_account_override(Some(target.to_string()));
        crate::auth::codex::set_active_account_override(Some(target.to_string()));
        assert!(crate::provider::provider_unavailability_detail_for_account(provider_id).is_none());
        let unrelated = if provider_id == "claude" {
            "openai"
        } else {
            "claude"
        };
        assert!(crate::provider::provider_unavailability_detail_for_account(unrelated).is_some());
        drop(busy);
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while let Some(event) = rx.recv().await {
                if matches!(event, ServerEvent::Done { id: 71 }) {
                    return;
                }
            }
            panic!("account switch must acknowledge completion");
        })
        .await
        .expect("account switch must finish after the agent becomes idle");
        for id in ["claude", "openai"] {
            crate::provider::clear_provider_unavailable_for_account(id);
        }
        crate::auth::claude::set_active_account_override(Some(other.to_string()));
        crate::auth::codex::set_active_account_override(Some(other.to_string()));
        crate::provider::clear_provider_unavailable_for_account(provider_id);
    }
    crate::auth::claude::set_active_account_override(previous_claude);
    crate::auth::codex::set_active_account_override(previous_openai);
}

#[tokio::test]
async fn notify_auth_changed_clears_renewed_claude_login_failure() {
    let _guard = EnvGuard::save(&[
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ]);
    let previous = crate::auth::claude::get_active_account_override();
    crate::auth::claude::set_active_account_override(Some("renewed-login".to_string()));
    crate::provider::record_provider_unavailable_for_account(
        "claude",
        "old refresh token rejected",
    );
    let provider: Arc<dyn Provider> = Arc::new(AuthChangeMockProvider::new());
    let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), Registry::empty())));
    let session_id = agent.lock().await.session_id().to_string();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::new());
    let (tx, mut rx) = mpsc::unbounded_channel();
    handle_notify_auth_changed(
        72,
        Some("claude".to_string()),
        None,
        false,
        &provider,
        &provider,
        &sessions,
        &session_id,
        &agent,
        &tx,
    )
    .await;
    recv_final_catalog_notification(&mut rx).await;
    assert!(crate::provider::provider_unavailability_detail_for_account("claude").is_none());
    crate::auth::claude::set_active_account_override(previous);
}
struct PinnedAccountSwitchProvider {
    route: StdRwLock<crate::provider::RouteSelection>,
}

#[async_trait]
impl Provider for PinnedAccountSwitchProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        panic!("account switch must not send a model request")
    }

    fn name(&self) -> &str {
        "OpenAI"
    }
    fn model(&self) -> String {
        self.route.read().unwrap().model.clone()
    }
    fn set_route_selection(
        &self,
        selection: &crate::provider::RouteSelection,
    ) -> anyhow::Result<()> {
        if selection.account_label() == Some("missing") {
            anyhow::bail!("No saved account named missing");
        }
        *self.route.write().unwrap() = selection.clone();
        Ok(())
    }
    fn oauth_account_label(&self) -> Option<String> {
        self.route
            .read()
            .unwrap()
            .account_label()
            .map(str::to_owned)
    }
    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(jcode_provider_core::ResolvedCredential::Oauth)
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            route: StdRwLock::new(self.route.read().unwrap().clone()),
        })
    }
}

#[tokio::test]
async fn account_switch_rebinds_pinned_session_and_acknowledges_same_model_identity() {
    let _guard = EnvGuard::save(&[]);
    let provider: Arc<dyn Provider> = Arc::new(PinnedAccountSwitchProvider {
        route: StdRwLock::new(crate::provider::RouteSelection {
            model: "arbitrary-future-model".into(),
            runtime_key: jcode_provider_core::RuntimeKey::OpenAIOAuth,
            api_method: "openai-oauth@first".into(),
            provider_label: "OpenAI".into(),
            detail: String::new(),
        }),
    });
    let mut session_agent = Agent::new(provider, Registry::empty());
    session_agent.persist_session_now().unwrap();
    let agent = Arc::new(Mutex::new(session_agent));
    let (tx, mut rx) = mpsc::unbounded_channel();
    for label in ["second", "third", "first"] {
        apply_account_switch(81, "openai", label, &mut *agent.lock().await, &tx);
        spawn_account_switch_refresh(
            81,
            "openai",
            Some(label.into()),
            Arc::clone(&agent),
            tx.clone(),
        );
        let mut acknowledged = false;
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while let Some(event) = rx.recv().await {
                match event {
                    ServerEvent::ModelChanged {
                        id: 81,
                        model,
                        provider_oauth_account_label,
                        error,
                        ..
                    } => {
                        assert_eq!(model, "arbitrary-future-model");
                        assert_eq!(provider_oauth_account_label.as_deref(), Some(label));
                        assert!(error.is_none());
                        acknowledged = true;
                    }
                    ServerEvent::Done { id: 81 } => break,
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        assert!(
            acknowledged,
            "a same-model account switch needs an identity acknowledgement"
        );
        let agent = agent.lock().await;
        assert_eq!(
            agent.provider_handle().oauth_account_label().as_deref(),
            Some(label)
        );
        assert_eq!(
            agent.session_route_api_method().as_deref(),
            Some(format!("openai-oauth@{label}").as_str())
        );
        let saved = crate::session::Session::load(agent.session_id()).unwrap();
        assert_eq!(saved.route_api_method, agent.session_route_api_method());
    }
    let mut agent = agent.lock().await;
    apply_account_switch(82, "openai", "missing", &mut agent, &tx);
    assert!(matches!(
        rx.try_recv(),
        Ok(ServerEvent::ModelChanged {
            id: 82,
            error: Some(_),
            ..
        })
    ));
    assert_eq!(
        agent.provider_handle().oauth_account_label().as_deref(),
        Some("first")
    );
    assert_eq!(
        agent.session_route_api_method().as_deref(),
        Some("openai-oauth@first")
    );
}

#[tokio::test]
async fn account_switch_cross_provider_uses_target_oauth_catalog() {
    let _guard = EnvGuard::save(&[]);
    let provider = Arc::new(AuthChangeMockProvider::new());
    *provider.state.routes_override.write().unwrap() = Some(vec![ModelRoute {
        catalog_metadata: Default::default(),
        model: "future-target-model".into(),
        provider: "Claude".into(),
        api_method: "claude-oauth@work".into(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }]);
    let agent = Agent::new(provider, Registry::empty());
    let selection = account_switch_selection(&agent, "anthropic", "personal").unwrap();
    assert_eq!(selection.model, "future-target-model");
    assert_eq!(selection.api_method, "claude-oauth@personal");
    assert_eq!(
        selection.runtime_key,
        jcode_provider_core::RuntimeKey::ClaudeOAuth
    );
}
