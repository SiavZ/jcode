// Purpose: Capture selection of OAuth fallback routes after a failed API-key turn.
// Invariants: Prefer current credentials to stale route metadata and retain remote metadata when no live credential exists.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// Provider exposing the same model via both a (broken) API key and a working
/// OAuth login, plus a `set_route_selection` that records the applied route.
/// Mirrors the user's case: Claude OAuth works but the API key is broken.
#[derive(Clone)]
struct DualMethodMockProvider {
    api_method: StdArc<StdMutex<String>>,
    applied: StdArc<StdMutex<Option<String>>>,
}

#[async_trait::async_trait]
impl Provider for DualMethodMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("DualMethodMockProvider")
    }

    fn name(&self) -> &str {
        "Claude"
    }

    fn model(&self) -> String {
        "claude-sonnet-4".to_string()
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        jcode_provider_core::AuthRoute::parse(&self.api_method.lock().unwrap())
            .map(|route| route.resolved_credential())
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "claude-sonnet-4".to_string(),
                provider: "Anthropic".to_string(),
                api_method: "claude-api".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "claude-sonnet-4".to_string(),
                provider: "Anthropic".to_string(),
                api_method: "claude-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
        ]
    }

    fn set_route_selection(&self, selection: &crate::provider::RouteSelection) -> Result<()> {
        *self.applied.lock().unwrap() = Some(selection.api_method.clone());
        *self.api_method.lock().unwrap() = selection.api_method.clone();
        Ok(())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

fn create_dual_method_test_app() -> (App, StdArc<StdMutex<Option<String>>>) {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let applied = StdArc::new(StdMutex::new(None));
    let provider: Arc<dyn Provider> = Arc::new(DualMethodMockProvider {
        api_method: StdArc::new(StdMutex::new("claude-api".to_string())),
        applied: applied.clone(),
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    // The active route is the (broken) API key.
    app.session.route_api_method = Some("claude-api".to_string());
    (app, applied)
}

#[test]
fn test_turn_error_offers_same_model_oauth_fallback() {
    with_temp_jcode_home(|| {
        let (mut app, _applied) = create_dual_method_test_app();

        app.handle_turn_error(
            "Anthropic API error (401 Unauthorized): {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"invalid x-api-key\"}}",
        );

        assert!(
            app.pending_fallback_offer.is_some(),
            "an auth error with a working OAuth route should arm a fallback offer"
        );
        let offer_msg = app
            .display_messages
            .iter()
            .find(|m| m.content.contains("to switch to"))
            .expect("offer message should be shown");
        assert!(offer_msg.content.contains("oauth") || offer_msg.content.contains("OAuth"));
    });
}

#[test]
fn test_apply_fallback_offer_switches_route_and_resends() {
    with_temp_jcode_home(|| {
        let (mut app, applied) = create_dual_method_test_app();

        app.handle_turn_error("Anthropic API error (401 Unauthorized): invalid x-api-key");
        assert!(app.pending_fallback_offer.is_some());

        let consumed = app.apply_pending_fallback_offer();
        assert!(consumed, "applying should consume the offer");
        assert!(app.pending_fallback_offer.is_none());
        assert!(app.pending_turn, "applying should queue a resend");
        assert_eq!(
            applied.lock().unwrap().as_deref(),
            Some("claude-oauth"),
            "should switch to the same-model OAuth route"
        );
    });
}

#[test]
fn test_apply_fallback_offer_no_offer_is_noop() {
    with_temp_jcode_home(|| {
        let (mut app, _applied) = create_dual_method_test_app();
        assert!(!app.apply_pending_fallback_offer());
    });
}

#[test]
fn test_fallback_uses_live_local_credential_over_stale_route() {
    with_temp_jcode_home(|| {
        let (mut app, _) = create_dual_method_test_app();
        app.session.route_api_method = Some("claude-oauth".to_string());

        assert_eq!(
            app.current_route_api_method().as_deref(),
            Some("claude-api")
        );
        assert!(app.offer_fallback_after_error("provider failed"));
        assert_eq!(
            app.pending_fallback_offer
                .as_ref()
                .unwrap()
                .selection
                .api_method,
            "claude-oauth",
            "the live API-key route must not be offered as its own fallback"
        );
    });
}

#[test]
fn test_fallback_uses_remote_openai_credential_over_stale_route() {
    with_temp_jcode_home(|| {
        let (mut app, _) = create_dual_method_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("OpenAI".to_string());
        app.remote_provider_model = Some("gpt-6-astra".to_string());
        app.remote_model_options = ["openai-api", "openai-oauth"]
            .into_iter()
            .map(|method| crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-6-astra".to_string(),
                provider: "OpenAI".to_string(),
                api_method: method.to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            })
            .collect();

        for (credential, active_method, alternative) in [
            (
                jcode_provider_core::ResolvedCredential::ApiKey,
                "openai-api",
                "openai-oauth",
            ),
            (
                jcode_provider_core::ResolvedCredential::Oauth,
                "openai-oauth",
                "openai-api",
            ),
        ] {
            app.remote_resolved_credential = Some(credential);
            // Stale bookkeeping must not make the live route look like an alternative.
            app.session.route_api_method = Some(alternative.to_string());
            assert_eq!(
                app.current_route_api_method().as_deref(),
                Some(active_method)
            );
            assert!(app.offer_fallback_after_error("OpenAI request failed"));
            assert_eq!(
                app.pending_fallback_offer
                    .as_ref()
                    .unwrap()
                    .selection
                    .api_method,
                alternative
            );

            // With no historical selection, the reported credential still lets
            // us offer a genuine same-model alternative instead of excluding both.
            app.session.route_api_method = None;
            assert_eq!(
                app.current_route_api_method().as_deref(),
                Some(active_method)
            );
        }

        app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
        app.session.route_api_method = Some("openai-oauth".to_string());
        app.remote_model_options
            .retain(|route| route.api_method == "openai-api");
        app.clear_pending_fallback_offer();
        assert!(
            !app.offer_fallback_after_error("OpenAI request failed"),
            "no offer is valid when only the active API-key route exists"
        );
        assert!(app.pending_fallback_offer.is_none());
    });
}

#[test]
fn test_fallback_remote_without_credential_preserves_route_metadata() {
    with_temp_jcode_home(|| {
        let (mut app, _) = create_dual_method_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("OpenAI".to_string());
        app.remote_resolved_credential = None;
        app.session.route_api_method = Some("openai-api-key".to_string());
        assert_eq!(
            app.current_route_api_method().as_deref(),
            Some("openai-api-key")
        );

        app.session.route_api_method = None;
        assert_eq!(app.current_route_api_method(), None);
    });
}
