// Purpose: Exercise active catalog refresh and OpenAI switch requests across available credential states.
// Invariants: Round-trip selected API methods and update explicit billing identity immediately after switching.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/openai_credentials.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/selection/session.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// └── external: std [test]
use super::*;

#[test]
fn model_capabilities_refresh_forwards_only_active_present_openai() {
    struct RefreshMock(std::sync::atomic::AtomicBool);

    #[async_trait::async_trait]
    impl Provider for RefreshMock {
        async fn complete(
            &self,
            _messages: &[Message],
            _tools: &[ToolDefinition],
            _system: &str,
            _resume_session_id: Option<&str>,
        ) -> Result<EventStream> {
            unreachable!("refresh checks must not start a completion")
        }

        fn name(&self) -> &str {
            "openai-refresh-mock"
        }

        fn model(&self) -> String {
            "gpt-5.4".to_string()
        }

        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(Self(std::sync::atomic::AtomicBool::new(
                self.model_capabilities_need_refresh(),
            )))
        }

        fn model_capabilities_need_refresh(&self) -> bool {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();
        let provider = test_multi_provider_with_openai();
        let underlying = Arc::new(RefreshMock(std::sync::atomic::AtomicBool::new(true)));
        *provider.openai.write().unwrap() = Some(underlying.clone());

        assert!(Provider::model_capabilities_need_refresh(&provider));

        underlying
            .0
            .store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(!Provider::model_capabilities_need_refresh(&provider));
        underlying
            .0
            .store(true, std::sync::atomic::Ordering::SeqCst);

        *provider.active.write().unwrap() = ActiveProvider::Claude;
        assert!(!Provider::model_capabilities_need_refresh(&provider));

        *provider.active.write().unwrap() = ActiveProvider::OpenAI;
        *provider.openai.write().unwrap() = None;
        assert!(!Provider::model_capabilities_need_refresh(&provider));
    });
}

#[test]
fn openai_model_switch_prefixes_preserve_oauth_vs_api_state_space() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _runtime_guard = rt.enter();
        let provider = test_multi_provider_with_openai();
        let models = known_openai_model_ids();
        let primary = models.first().expect("at least one OpenAI model").as_str();
        let alternate = models.get(1).map(String::as_str).unwrap_or(primary);

        let cases = [
            vec![
                (
                    format!("openai-api:{primary}"),
                    openai::OpenAICredentialMode::ApiKey,
                    primary,
                ),
                (
                    format!("openai-oauth:{alternate}"),
                    openai::OpenAICredentialMode::OAuth,
                    alternate,
                ),
            ],
            vec![
                (
                    format!("openai-oauth:{primary}"),
                    openai::OpenAICredentialMode::OAuth,
                    primary,
                ),
                (
                    format!("openai-api:{alternate}"),
                    openai::OpenAICredentialMode::ApiKey,
                    alternate,
                ),
                (
                    format!("openai-oauth:{primary}"),
                    openai::OpenAICredentialMode::OAuth,
                    primary,
                ),
            ],
        ];

        for sequence in cases {
            for (request, expected_mode, expected_model) in sequence {
                provider
                    .set_model(&request)
                    .unwrap_or_else(|err| panic!("switch {request} should succeed: {err}"));
                assert_eq!(
                    provider.active_provider(),
                    ActiveProvider::OpenAI,
                    "{request}"
                );
                assert_eq!(provider.model(), expected_model, "{request}");
                assert_eq!(
                    provider
                        .openai_provider()
                        .expect("OpenAI provider")
                        .credential_mode(),
                    expected_mode,
                    "{request}"
                );
            }
        }
    });
}

#[test]
fn openai_model_route_roundtrip_preserves_auth_method_for_model_switches() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _runtime_guard = rt.enter();
        let provider = test_multi_provider_with_openai();
        let models = known_openai_model_ids();
        let primary = models.first().expect("at least one OpenAI model").as_str();
        let alternate = models.get(1).map(String::as_str).unwrap_or(primary);

        // This mirrors the /model picker path: the selected ModelRoute becomes a
        // default/session model + provider key, then a future /model switch uses
        // that persisted provider key to reconstruct the provider-prefixed
        // request. The important invariant is that OpenAI OAuth and API key are
        // distinct states even though both execute in ActiveProvider::OpenAI.
        let route_cases = [
            (
                primary,
                "openai-oauth",
                "openai-oauth",
                "openai-oauth",
                openai::OpenAICredentialMode::OAuth,
            ),
            (
                alternate,
                "openai-api-key",
                "openai-api",
                "openai-api",
                openai::OpenAICredentialMode::ApiKey,
            ),
            (
                primary,
                "openai-api",
                "openai-api",
                "openai-api",
                openai::OpenAICredentialMode::ApiKey,
            ),
        ];

        for (bare_model, api_method, expected_provider_key, expected_prefix, expected_mode) in
            route_cases
        {
            let selection =
                MultiProvider::default_model_selection_from_route(bare_model, api_method, "OpenAI");
            assert_eq!(
                selection.model_spec,
                format!("{expected_prefix}:{bare_model}")
            );
            assert_eq!(
                selection.provider_key.as_deref(),
                Some(expected_provider_key)
            );

            let request = MultiProvider::model_switch_request_for_session_model(
                bare_model,
                selection.provider_key.as_deref(),
            );
            assert_eq!(request, format!("{expected_prefix}:{bare_model}"));

            provider
                .set_model(&request)
                .unwrap_or_else(|err| panic!("/model switch {request} should succeed: {err}"));
            assert_eq!(
                provider.active_provider(),
                ActiveProvider::OpenAI,
                "{request}"
            );
            assert_eq!(provider.model(), bare_model, "{request}");
            assert_eq!(
                provider
                    .openai_provider()
                    .expect("OpenAI provider")
                    .credential_mode(),
                expected_mode,
                "{request}"
            );
        }
    });
}

#[test]
fn active_explicit_credential_reflects_openai_switch_immediately_and_none_for_auto() {
    use jcode_provider_core::{Provider, ResolvedCredential};
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _runtime_guard = rt.enter();
        let provider = test_multi_provider_with_openai();
        let model = known_openai_model_ids()
            .first()
            .expect("at least one OpenAI model")
            .clone();

        // Fresh provider with both credentials present defaults to auto, which
        // has no explicit pin: the info widget must fall back to its cached
        // heuristic instead of asserting an OAuth-vs-API choice the user never
        // made.
        assert_eq!(
            provider.active_explicit_credential(),
            None,
            "auto mode must not report an explicit pin"
        );

        // Switching to the API-key route pins the credential in memory, so the
        // widget must report API key on the very next read with no cache delay.
        provider
            .set_model(&format!("openai-api:{model}"))
            .expect("switch to OpenAI API key");
        assert_eq!(
            provider.active_explicit_credential(),
            Some(ResolvedCredential::ApiKey),
            "explicit API-key switch must be visible immediately"
        );

        // Switching back to OAuth flips it back just as immediately.
        provider
            .set_model(&format!("openai-oauth:{model}"))
            .expect("switch to OpenAI OAuth");
        assert_eq!(
            provider.active_explicit_credential(),
            Some(ResolvedCredential::Oauth),
            "explicit OAuth switch must be visible immediately"
        );
    });
}

#[test]
fn openai_model_routes_cover_oauth_api_and_no_auth_state_space() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _runtime_guard = rt.enter();
        let model = known_openai_model_ids()
            .first()
            .expect("at least one OpenAI model")
            .clone();

        let provider = test_multi_provider_with_openai();
        let routes = provider.model_routes();
        let methods = routes
            .iter()
            .filter(|route| route.provider == "OpenAI" && route.model == model)
            .map(|route| (route.api_method.as_str(), route.available))
            .collect::<Vec<_>>();
        let account_label =
            crate::auth::codex::active_account_label().expect("saved OpenAI account");
        assert!(
            methods.iter().any(|(method, available)| {
                ModelRouteApiMethod::parse(method) == ModelRouteApiMethod::OpenAIOAuth
                    && jcode_provider_core::oauth_account_label(method)
                        == Some(account_label.as_str())
                    && *available
            }),
            "routes: {methods:?}"
        );
        assert!(
            methods.contains(&("openai-api-key", true)),
            "routes: {methods:?}"
        );
        let web_routes = routes
            .iter()
            .filter(|route| route.model == CHATGPT_WEB_MODEL)
            .collect::<Vec<_>>();
        assert!(
            web_routes.is_empty(),
            "unobserved legacy route must not be advertised: {web_routes:?}"
        );

        crate::env::remove_var("OPENAI_API_KEY");
        crate::auth::AuthStatus::invalidate_cache();
        let oauth_only = provider.model_routes();
        let oauth_only_methods = oauth_only
            .iter()
            .filter(|route| route.provider == "OpenAI" && route.model == model)
            .map(|route| route.api_method.as_str())
            .collect::<Vec<_>>();
        assert_eq!(oauth_only_methods.len(), 1);
        assert_eq!(
            ModelRouteApiMethod::parse(oauth_only_methods[0]),
            ModelRouteApiMethod::OpenAIOAuth
        );
        assert_eq!(
            jcode_provider_core::oauth_account_label(oauth_only_methods[0]),
            Some(account_label.as_str())
        );

        crate::env::set_var("OPENAI_API_KEY", "sk-test-openai-api-key");
        std::fs::remove_file(
            crate::storage::jcode_dir()
                .unwrap()
                .join("openai-auth.json"),
        )
        .expect("remove oauth credentials");
        crate::auth::AuthStatus::invalidate_cache();
        let api_only = provider.model_routes();
        let api_only_methods = api_only
            .iter()
            .filter(|route| route.provider == "OpenAI" && route.model == model)
            .map(|route| route.api_method.as_str())
            .collect::<Vec<_>>();
        assert_eq!(api_only_methods, vec!["openai-api-key"]);
    });
}
