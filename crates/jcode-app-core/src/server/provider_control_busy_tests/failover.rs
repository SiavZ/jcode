// Purpose: Verify automatic route switches revalidate after waiting for a busy agent and honor API pool membership and window failover policy.
// Invariants: An ineligible automatic switch is canceled without changing the model, metered keys stay manual by default, and manual choices still apply.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control_busy_tests/failover.rs
// ├── crates/jcode-app-core/src/server/provider_control_busy_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn automatic_failover_revalidates_after_waiting_for_agent_lock() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let (provider, agent, tx, mut rx) = test_agent("session_rejected_auto_route").await;
    let initial_model = provider.model();
    let selection = crate::provider::RouteSelection {
        model: "gpt-6.1-sol".to_string(),
        runtime_key: jcode_provider_core::RuntimeKey::OpenAIOAuth,
        api_method: "openai-oauth@nonexistent-failover-test-account".to_string(),
        provider_label: "OpenAI".to_string(),
        detail: String::new(),
    };
    let lock = agent.lock().await;
    timeout(
        Duration::from_millis(100),
        handle_set_route(29, selection, true, &agent, &tx),
    )
    .await
    .expect("route request must not block on the agent lock");
    assert!(rx.try_recv().is_err());
    drop(lock);
    let event = timeout(Duration::from_secs(1), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(event, ServerEvent::ModelChanged { id: 29, error: Some(error), .. }
        if error.contains("Auto-switch canceled"))
    );
    assert_eq!(provider.model(), initial_model);
}

#[tokio::test]
async fn automatic_failover_source_respects_current_api_pool_membership() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    struct ApiSource;
    #[async_trait]
    impl Provider for ApiSource {
        async fn complete(
            &self,
            _: &[Message],
            _: &[ToolDefinition],
            _: &str,
            _: Option<&str>,
        ) -> anyhow::Result<EventStream> {
            panic!("must not send")
        }
        fn name(&self) -> &str {
            "OpenAI"
        }
        fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
            Some(jcode_provider_core::ResolvedCredential::ApiKey)
        }
        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(Self)
        }
    }
    let agent = Agent::new(Arc::new(ApiSource), crate::tool::Registry::empty());
    assert!(
        !automatic_failover_source_is_pool_member(&agent),
        "metered keys stay manual by default"
    );
    let mut pool = crate::auth::account_pool::AccountPool::default();
    pool.members.push("openai-api".to_string());
    pool.save().unwrap();
    assert!(automatic_failover_source_is_pool_member(&agent));
    pool.members.clear();
    pool.excluded.push("openai-api".to_string());
    pool.save().unwrap();
    assert!(
        !automatic_failover_source_is_pool_member(&agent),
        "a source moved below the boundary must stay manual"
    );
}

/// An automatic route switch to another account of the same provider honors
/// the window's same-provider policy; a manual choice still works.
#[tokio::test]
async fn automatic_set_route_honors_window_account_failover_policy() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let home = tempfile::tempdir().unwrap();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    struct ApiSource(StdMutex<String>);
    #[async_trait]
    impl Provider for ApiSource {
        async fn complete(
            &self,
            _: &[Message],
            _: &[ToolDefinition],
            _: &str,
            _: Option<&str>,
        ) -> anyhow::Result<EventStream> {
            panic!("must not send")
        }
        fn name(&self) -> &str {
            "OpenAI"
        }
        fn model(&self) -> String {
            self.0.lock().unwrap().clone()
        }
        fn set_model(&self, model: &str) -> anyhow::Result<()> {
            *self.0.lock().unwrap() = model.rsplit(':').next().unwrap_or(model).into();
            Ok(())
        }
        fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
            Some(jcode_provider_core::ResolvedCredential::ApiKey)
        }
        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(Self(StdMutex::new(self.model())))
        }
    }
    crate::auth::account_pool::AccountPool {
        members: vec!["openai-api".into()],
        ..Default::default()
    }
    .save()
    .unwrap();
    let provider = Arc::new(ApiSource(StdMutex::new("gpt-5.4".into())));
    let mut session =
        crate::session::Session::create_with_id("session_policy_route".into(), None, None);
    session.account_failover = Some(false);
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider.clone(),
        crate::tool::Registry::empty(),
        session,
        None,
    )));
    let selection = crate::provider::RouteSelection {
        model: "gpt-5.4-mini".into(),
        runtime_key: jcode_provider_core::RuntimeKey::OpenAIApiKey,
        api_method: "openai-api".into(),
        provider_label: "OpenAI".into(),
        detail: String::new(),
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut errors = Vec::new();
    for automatic in [true, false] {
        handle_set_route(41, selection.clone(), automatic, &agent, &tx).await;
        let event = timeout(Duration::from_secs(1), rx.recv())
            .await
            .unwrap()
            .unwrap();
        let ServerEvent::ModelChanged { error, .. } = event else {
            panic!("unexpected {event:?}");
        };
        errors.push((error, provider.model()));
    }
    match prev_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    crate::config::Config::invalidate_cache();
    assert!(
        errors[0]
            .0
            .as_deref()
            .is_some_and(|e| e.contains("same-provider account failover is off")),
        "{errors:?}"
    );
    assert_eq!(errors[0].1, "gpt-5.4", "automatic switch blocked");
    assert_eq!(
        errors[1],
        (None, "gpt-5.4-mini".into()),
        "manual switch allowed"
    );
}
