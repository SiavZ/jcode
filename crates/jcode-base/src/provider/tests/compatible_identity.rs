// Purpose: Exercise bare model switches, configured defaults and custom identifiers on compatible profiles.
// Invariants: Keep cataloged models local and preserve literal at-sign identifiers on direct routes.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/compatible_identity.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [test]
use super::*;

#[test]
fn test_bare_model_served_by_active_catalog_profile_stays_on_that_profile() {
    with_clean_provider_test_env(|| {
        let profile = crate::provider_catalog::OPENCODE_GO_PROFILE;
        crate::env::set_var(profile.api_key_env, "test-opencode-go-key");
        crate::provider_catalog::force_apply_openai_compatible_profile_env(Some(profile));
        let runtime = test_openrouter_runtime().expect("OpenCode Go runtime should initialize");
        runtime
            .set_model("kimi-k2.5")
            .expect("initial OpenCode Go model should be selectable");
        let provider = test_multi_provider_with_openrouter(runtime);

        assert!(provider.model_routes().iter().any(|route| {
            route.model == "deepseek-v4-flash"
                && route.api_method == "openai-compatible:opencode-go"
                && route.available
        }));
        provider
            .set_model("deepseek-v4-flash")
            .expect("bare catalog model should stay on OpenCode Go");

        assert_eq!(provider.model(), "deepseek-v4-flash");
        assert_eq!(
            provider
                .active_openrouter_execution_provider()
                .and_then(|runtime| runtime.direct_openai_compatible_route_parts())
                .map(|(_, api_method, _)| api_method),
            Some("openai-compatible:opencode-go".to_string())
        );
    });
}

#[test]
fn test_bare_model_absent_from_active_catalog_profile_still_rebinds_to_openrouter() {
    with_clean_provider_test_env(|| {
        let profile = crate::provider_catalog::OPENCODE_GO_PROFILE;
        crate::env::set_var(profile.api_key_env, "test-opencode-go-key");
        crate::provider_catalog::force_apply_openai_compatible_profile_env(Some(profile));
        let runtime = test_openrouter_runtime().expect("OpenCode Go runtime should initialize");
        runtime
            .set_model("kimi-k2.5")
            .expect("initial OpenCode Go model should be selectable");
        let provider = test_multi_provider_with_openrouter(runtime);

        let error = provider
            .set_model("not-in-opencode-go-catalog")
            .expect_err("unknown bare model should still attempt native OpenRouter");

        assert!(
            error.to_string().contains("OPENROUTER_API_KEY"),
            "unexpected rebind error: {error:#}"
        );
        assert_eq!(provider.model(), "kimi-k2.5");
        assert_eq!(
            provider
                .active_openrouter_execution_provider()
                .and_then(|runtime| runtime.direct_openai_compatible_route_parts())
                .map(|(_, api_method, _)| api_method),
            Some("openai-compatible:opencode-go".to_string())
        );
    });
}

#[test]
fn test_active_compatible_route_preserves_custom_at_sign_model_ids() {
    with_clean_provider_test_env(|| {
        with_env_var("OPENROUTER_API_KEY", "test-openrouter-key", || {
            with_env_var("JCODE_OPENROUTER_PROVIDER_FEATURES", "0", || {
                with_env_var(
                    "JCODE_OPENROUTER_API_BASE",
                    "https://compat.example.test/v1",
                    || {
                        let openrouter = test_openrouter_runtime()
                            .expect("custom compatible provider should initialize");
                        let provider = MultiProvider {
                            anthropic: RwLock::new(None),
                            openai: RwLock::new(None),
                            copilot_api: RwLock::new(None),
                            antigravity: RwLock::new(None),
                            gemini: RwLock::new(None),
                            cursor: RwLock::new(None),
                            claude_code: RwLock::new(None),
                            bedrock: RwLock::new(None),
                            openrouter: RwLock::new(Some(openrouter)),
                            openai_compatible_profiles: RwLock::new(
                                std::collections::HashMap::new(),
                            ),
                            active_openai_compatible_profile: RwLock::new(None),
                            session_id: RwLock::new(None),
                            active: RwLock::new(ActiveProvider::OpenRouter),
                            startup_notices: RwLock::new(Vec::new()),
                            initial_provider: Some(ActiveProvider::OpenRouter),
                            catalog_scope: next_catalog_scope(),
                            routes_memo: std::sync::Mutex::new(None),
                            post_auth_refreshes_pending: Arc::new(
                                std::sync::atomic::AtomicUsize::new(0),
                            ),
                            account_failover: Default::default(),
                        };

                        provider
                            .set_model("gpt-5.4@OpenAI")
                            .expect("custom compatible provider should preserve @ in model IDs");

                        assert_eq!(provider.active_provider(), ActiveProvider::OpenRouter);
                        assert_eq!(provider.model(), "gpt-5.4@OpenAI");
                    },
                )
            })
        })
    });
}

#[test]
fn test_config_default_provider_openai_compatible_keeps_gpt_model_provider_local() {
    with_clean_provider_test_env(|| {
        with_env_var(
            "JCODE_OPENAI_COMPAT_API_BASE",
            "https://compat.example.test/v1",
            || {
                with_env_var("JCODE_OPENAI_COMPAT_API_KEY_NAME", "OPENAI_API_KEY", || {
                    with_env_var("OPENAI_API_KEY", "test-compatible-key", || {
                        crate::provider_catalog::force_apply_openai_compatible_profile_env(Some(
                            crate::provider_catalog::OPENAI_COMPAT_PROFILE,
                        ));
                        let openrouter = test_openrouter_runtime()
                            .expect("OpenAI-compatible provider should initialize");
                        let provider = MultiProvider {
                            anthropic: RwLock::new(None),
                            openai: RwLock::new(None),
                            copilot_api: RwLock::new(None),
                            antigravity: RwLock::new(None),
                            gemini: RwLock::new(None),
                            cursor: RwLock::new(None),
                            claude_code: RwLock::new(None),
                            bedrock: RwLock::new(None),
                            openrouter: RwLock::new(Some(openrouter)),
                            openai_compatible_profiles: RwLock::new(
                                std::collections::HashMap::new(),
                            ),
                            active_openai_compatible_profile: RwLock::new(None),
                            session_id: RwLock::new(None),
                            active: RwLock::new(ActiveProvider::OpenRouter),
                            startup_notices: RwLock::new(Vec::new()),
                            initial_provider: None,
                            catalog_scope: next_catalog_scope(),
                            routes_memo: std::sync::Mutex::new(None),
                            post_auth_refreshes_pending: Arc::new(
                                std::sync::atomic::AtomicUsize::new(0),
                            ),
                            account_failover: Default::default(),
                        };

                        provider
                            .set_config_default_model("gpt-5.5", Some("openai-compatible"))
                            .expect(
                                "configured OpenAI-compatible default model should apply locally",
                            );

                        assert_eq!(provider.active_provider(), ActiveProvider::OpenRouter);
                        assert_eq!(provider.model(), "gpt-5.5");
                        assert_eq!(
                            crate::provider_catalog::runtime_provider_display_name(provider.name()),
                            "OpenAI-compatible"
                        );
                    })
                })
            },
        )
    });
}

#[test]
fn test_custom_compatible_model_routes_do_not_request_openrouter_rewrite() {
    with_clean_provider_test_env(|| {
        with_env_var("OPENROUTER_API_KEY", "test-openrouter-key", || {
            with_env_var("JCODE_OPENROUTER_PROVIDER_FEATURES", "0", || {
                with_env_var(
                    "JCODE_OPENROUTER_API_BASE",
                    "https://compat.example.test/v1",
                    || {
                        let openrouter = test_openrouter_runtime()
                            .expect("custom compatible provider should initialize");
                        let provider = MultiProvider {
                            anthropic: RwLock::new(None),
                            openai: RwLock::new(None),
                            copilot_api: RwLock::new(None),
                            antigravity: RwLock::new(None),
                            gemini: RwLock::new(None),
                            cursor: RwLock::new(None),
                            claude_code: RwLock::new(None),
                            bedrock: RwLock::new(None),
                            openrouter: RwLock::new(Some(openrouter)),
                            openai_compatible_profiles: RwLock::new(
                                std::collections::HashMap::new(),
                            ),
                            active_openai_compatible_profile: RwLock::new(None),
                            session_id: RwLock::new(None),
                            active: RwLock::new(ActiveProvider::OpenRouter),
                            startup_notices: RwLock::new(Vec::new()),
                            initial_provider: Some(ActiveProvider::OpenRouter),
                            catalog_scope: next_catalog_scope(),
                            routes_memo: std::sync::Mutex::new(None),
                            post_auth_refreshes_pending: Arc::new(
                                std::sync::atomic::AtomicUsize::new(0),
                            ),
                            account_failover: Default::default(),
                        };

                        provider.set_model("claude-opus4.6-thinking").expect(
                            "active OpenAI-compatible route should accept opaque model IDs",
                        );

                        let routes = provider.model_routes();
                        assert!(routes.iter().any(|route| {
                            route.model == "claude-opus4.6-thinking"
                                && route.provider == "OpenAI-compatible"
                                && route.api_method == "openai-compatible"
                        }));
                        assert!(!routes.iter().any(|route| {
                            route.model == "claude-opus4.6-thinking"
                                && route.provider == "auto"
                                && route.api_method == "openrouter"
                        }));
                    },
                )
            })
        })
    });
}

#[test]
fn test_configured_direct_compatible_profiles_are_listed_without_openrouter_key() {
    with_clean_provider_test_env(|| {
        with_env_var("DEEPSEEK_API_KEY", "test-deepseek-key", || {
            with_env_var("KIMI_API_KEY", "test-kimi-key", || {
                let provider = MultiProvider {
                    anthropic: RwLock::new(None),
                    openai: RwLock::new(None),
                    copilot_api: RwLock::new(None),
                    antigravity: RwLock::new(None),
                    gemini: RwLock::new(None),
                    cursor: RwLock::new(None),
                    claude_code: RwLock::new(None),
                    bedrock: RwLock::new(None),
                    openrouter: RwLock::new(None),
                    openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
                    active_openai_compatible_profile: RwLock::new(None),
                    session_id: RwLock::new(None),
                    active: RwLock::new(ActiveProvider::OpenAI),
                    startup_notices: RwLock::new(Vec::new()),
                    initial_provider: None,
                    catalog_scope: next_catalog_scope(),
                    routes_memo: std::sync::Mutex::new(None),
                    post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                    account_failover: Default::default(),
                };

                let routes = provider.model_routes();
                assert!(routes.iter().any(|route| {
                    route.model == "deepseek-v4-flash"
                        && route.provider == "DeepSeek"
                        && route.api_method == "openai-compatible:deepseek"
                        && route.available
                }));
                assert!(routes.iter().any(|route| {
                    route.model == "deepseek-v4-pro"
                        && route.provider == "DeepSeek"
                        && route.api_method == "openai-compatible:deepseek"
                        && route.available
                }));
                assert!(routes.iter().any(|route| {
                    route.model == "kimi-for-coding"
                        && route.provider == "Kimi Code"
                        && route.api_method == "openai-compatible:kimi"
                        && route.available
                }));
                assert!(
                    !routes
                        .iter()
                        .any(|route| route.model == "openrouter models")
                );
            })
        })
    });
}
