// Purpose: Exercise unbound prompts, worker onboarding and unsupported vault providers.
// Invariants: Allow uncatalogued local models while rejecting placeholders and unintended provider fallback.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/inference/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use crate::provider::RouteSelection;

struct Local(&'static str, Mutex<bool>);

#[async_trait::async_trait]
impl Provider for Local {
    fn name(&self) -> &str {
        "local"
    }
    fn model(&self) -> String {
        self.0.into()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self(self.0, Mutex::new(self.automatic_model_fallback())))
    }
    fn set_model(&self, _: &str) -> Result<()> {
        *self.1.lock().unwrap() = false;
        Ok(())
    }
    fn set_onboarding_route(&self, route: &RouteSelection) -> Result<()> {
        anyhow::ensure!(
            route.model == self.0 && route.api_method == "copilot",
            "wrong route"
        );
        *self.1.lock().unwrap() = true;
        Ok(())
    }
    fn automatic_model_fallback(&self) -> bool {
        *self.1.lock().unwrap()
    }
    fn set_automatic_model_fallback_for(&self, model: &str, method: Option<&str>) {
        if model == self.0 && method == Some("copilot") {
            *self.1.lock().unwrap() = true;
        }
    }
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        panic!("readiness must not probe inference")
    }
}

#[tokio::test]
async fn unbound_worker_prompt_cannot_be_sent() {
    let error = send_turn(
        "http://127.0.0.1:1",
        "test",
        "grant",
        "worker",
        "stay local",
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        jcode_provider_core::failover::MISSING_PROVIDER
    );
}

#[test]
fn worker_route_rejects_placeholders_but_allows_uncatalogued_local_models() {
    let route = |model| worker_turn_route(&Local(model, Default::default()));
    for invalid in [" ", "Loading models…", "copilot models", "bad\nmodel"] {
        let error = route(invalid).unwrap_err();
        assert!(error.to_string().contains("/model"));
    }
    let custom = "local/org-model:latest";
    assert_eq!(route(custom).unwrap().model, custom);
}

#[test]
fn worker_onboarding_preserves_automatic_intent_until_a_manual_pin() -> Result<()> {
    use jcode_env::EnvVarGuard;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let _env = [
        EnvVarGuard::set(SERVERLESS_URL_ENV, "http://127.0.0.1:1"),
        EnvVarGuard::set(SERVERLESS_TENANT_ENV, "test"),
        EnvVarGuard::set(SERVERLESS_GRANT_ENV, "test-grant"),
        EnvVarGuard::set(SERVERLESS_PROVIDER_ENV, "worker"),
    ];
    let local = Arc::new(Local("future-default", Default::default()));
    let relay = ServerlessGatewayProvider::from_env_with_inference(local)?;
    let mut route = RouteSelection {
        model: relay.model(),
        api_method: "other".into(),
        runtime_key: jcode_provider_core::RuntimeKey::Copilot,
        provider_label: "Copilot".into(),
        detail: String::new(),
    };
    relay.lock_serving().model = Some("previous".into());
    assert!(relay.set_onboarding_route(&route).is_err());
    assert_eq!(relay.serving_model().as_deref(), Some("previous"));
    route.api_method = "copilot".into();
    relay.set_onboarding_route(&route)?;
    assert!(relay.serving_model().is_none());
    assert!(relay.automatic_model_fallback());
    assert!(!relay.automatic_account_failover());
    relay.set_route_selection(&route)?;
    assert!(!relay.automatic_model_fallback());
    relay.set_automatic_model_fallback_for(&route.model, Some("other"));
    assert!(!relay.automatic_model_fallback());
    relay.set_automatic_model_fallback_for(&route.model, Some(&route.api_method));
    assert!(relay.automatic_model_fallback());
    Ok(())
}

#[test]
fn unsupported_vault_slots_do_not_select_anthropic() {
    let mut credentials = HashMap::from([("gemini".into(), "key".into())]);
    assert_eq!(bootstrap_provider("auto", &credentials), "worker");
    credentials.insert("gemini#2".into(), "second".into());
    assert_eq!(bootstrap_provider("auto", &credentials), "worker");
    credentials.insert("openai".into(), "native".into());
    assert_eq!(bootstrap_provider("auto", &credentials), "openai");
    for requested in [
        "gemini",
        "gemini-api",
        "ollama",
        "openrouter",
        "bedrock",
        "copilot",
        "antigravity",
    ] {
        assert_eq!(bootstrap_provider(requested, &credentials), "worker");
    }
}

/// The gateway may summarize a long history before it sends the prompt. Such a
/// request ran nothing of the turn, so a limit after it still parks the turn.
#[test]
fn only_the_turns_own_finished_answer_counts_as_work() -> Result<()> {
    let provider: Arc<dyn Provider> = Arc::new(Local("local", Default::default()));
    let text = || StreamEvent::TextDelta("text".into());
    let tool = || StreamEvent::ToolUseStart {
        id: "t1".into(),
        name: "bash".into(),
    };
    let end = || StreamEvent::MessageEnd { stop_reason: None };
    for (root, events, resendable) in [
        (false, vec![text(), end()], true),
        (false, vec![tool(), end()], false),
        (true, vec![text(), end()], false),
    ] {
        let binding = Binding::new("session", &provider, watch::channel(Default::default()).0);
        let (local, earlier) = bound_inference_provider(&binding.0, "session", root)?;
        let observe = earlier.observe(local.as_ref());
        let seen = format!("{events:?}");
        events.into_iter().for_each(|event| observe(&Ok(event)));
        assert!(earlier.finish(|| true));
        let (_, request) = bound_inference_provider(&binding.0, "session", true)?;
        assert!(request.fail(anyhow::anyhow!("Usage limit reached"), |_| true));
        let body = "turn execution or persistence failed: Usage limit reached";
        let refusal = harmless_refusal(&binding.0, "session", body);
        assert_eq!(refusal.is_some(), resendable, "root={root}: {seen}");
    }
    Ok(())
}
