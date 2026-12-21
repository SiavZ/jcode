// Purpose: Exercise OpenRouter profile preservation and hot initialization of Copilot, Antigravity, Gemini and Cursor.
// Invariants: Protect existing explicit profile selections and ignore display-only catalog age changes.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [test]
use super::*;

#[test]
fn test_on_auth_changed_hot_initializes_openrouter_and_marks_routes_available() {
    with_clean_provider_test_env(|| {
        with_env_var("OPENROUTER_API_KEY", "test-openrouter-key", || {
            with_env_var("JCODE_OPENROUTER_MODEL_CATALOG", "0", || {
                let runtime = enter_test_runtime();
                let _enter = runtime.enter();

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
                    active: RwLock::new(ActiveProvider::OpenRouter),
                    startup_notices: RwLock::new(Vec::new()),
                    initial_provider: Some(ActiveProvider::OpenRouter),
                    catalog_scope: next_catalog_scope(),
                    routes_memo: std::sync::Mutex::new(None),
                    post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                    account_failover: Default::default(),
                };

                provider.on_auth_changed();

                assert!(provider.openrouter.read().unwrap().is_some());
                assert!(
                    provider
                        .model_routes()
                        .iter()
                        .any(|route| { route.api_method == "openrouter" && route.available })
                );
            })
        })
    });
}

#[test]
fn test_on_auth_changed_preserves_openrouter_model_and_explicit_provider_pin() {
    with_clean_provider_test_env(|| {
        with_env_var("OPENROUTER_API_KEY", "test-openrouter-key", || {
            with_env_var("JCODE_OPENROUTER_MODEL_CATALOG", "0", || {
                let runtime = enter_test_runtime();
                let _enter = runtime.enter();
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
                    active: RwLock::new(ActiveProvider::OpenRouter),
                    startup_notices: RwLock::new(Vec::new()),
                    initial_provider: Some(ActiveProvider::OpenRouter),
                    catalog_scope: next_catalog_scope(),
                    routes_memo: std::sync::Mutex::new(None),
                    post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                    account_failover: Default::default(),
                };

                provider.on_auth_changed();
                provider
                    .set_model("openrouter:z-ai/glm-5.2@Novita")
                    .expect("set explicitly pinned OpenRouter model");
                let original = provider.openrouter_provider().expect("OpenRouter runtime");

                provider.on_auth_changed();

                let replacement = provider
                    .openrouter_provider()
                    .expect("replacement OpenRouter runtime");
                assert!(!Arc::ptr_eq(&original, &replacement));
                assert_eq!(provider.model(), "z-ai/glm-5.2");
                assert_eq!(
                    provider
                        .explicit_provider_pin_for_current_model()
                        .as_deref(),
                    Some("Novita")
                );
            })
        })
    });
}

#[test]
fn test_on_auth_changed_hot_initializes_copilot_and_marks_routes_available() {
    with_clean_provider_test_env(|| {
        with_env_var("GITHUB_TOKEN", "gho_test_token", || {
            crate::auth::AuthStatus::invalidate_cache();
            let runtime = enter_test_runtime();
            let _enter = runtime.enter();

            // The concrete Copilot runtime lives downstream; register the
            // shared test stub through the composition-root registry.
            external::register_external_provider(external::COPILOT_RUNTIME, || {
                test_copilot_runtime()
            });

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
                active: RwLock::new(ActiveProvider::Copilot),
                startup_notices: RwLock::new(Vec::new()),
                initial_provider: Some(ActiveProvider::Copilot),
                catalog_scope: next_catalog_scope(),
                routes_memo: std::sync::Mutex::new(None),
                post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                account_failover: Default::default(),
            };

            provider.on_auth_changed();

            assert!(provider.copilot_api.read().unwrap().is_some());
            assert!(provider.model_routes().iter().any(|route| {
                route.provider == "Copilot" && route.api_method == "copilot" && route.available
            }));
            assert!(!models::is_agent_model_for_failover(
                "claude-opus-4.6",
                "copilot"
            ));
            let worker = provider.fork();
            worker.set_model("copilot:gpt-5.4").unwrap();
            assert_eq!(worker.model(), "gpt-5.4");
            assert_eq!(provider.model(), copilot::DEFAULT_MODEL);
        })
    });
}

#[test]
fn test_startup_initializes_antigravity_from_official_cli() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();

        // The concrete Antigravity runtime lives downstream; register the
        // shared test stub through the composition-root registry.
        external::register_external_provider(external::ANTIGRAVITY_RUNTIME, || {
            test_antigravity_runtime()
        });

        crate::auth::antigravity::save_tokens(&crate::auth::antigravity::AntigravityTokens {
            access_token: "expired-access-token".to_string(),
            refresh_token: "refresh-token".to_string(),
            expires_at: 1,
            email: None,
            project_id: None,
        })
        .expect("save expired antigravity auth");
        crate::env::set_var("JCODE_ANTIGRAVITY_CLI", std::env::current_exe().unwrap());

        let auth_status = crate::auth::AuthStatus::check_fast();
        let provider = MultiProvider::from_auth_status(auth_status);

        assert!(provider.antigravity_provider().is_some());
        assert!(provider.model_routes().iter().any(|route| {
            route.provider == "Antigravity" && route.api_method == "https" && route.available
        }));
    });
}

#[test]
fn test_on_auth_changed_hot_initializes_antigravity_from_official_cli() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();

        // The concrete Antigravity runtime lives downstream; register the
        // shared test stub through the composition-root registry.
        external::register_external_provider(external::ANTIGRAVITY_RUNTIME, || {
            test_antigravity_runtime()
        });

        crate::auth::antigravity::save_tokens(&crate::auth::antigravity::AntigravityTokens {
            access_token: "expired-access-token".to_string(),
            refresh_token: "refresh-token".to_string(),
            expires_at: 1,
            email: None,
            project_id: None,
        })
        .expect("save expired antigravity auth");
        crate::env::set_var("JCODE_ANTIGRAVITY_CLI", std::env::current_exe().unwrap());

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
            active: RwLock::new(ActiveProvider::Antigravity),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: Some(ActiveProvider::Antigravity),
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        provider.on_auth_changed();

        assert!(provider.antigravity_provider().is_some());
        assert!(provider.model_routes().iter().any(|route| {
            route.provider == "Antigravity" && route.api_method == "https" && route.available
        }));
    });
}

#[test]
fn test_multi_provider_antigravity_routes_do_not_include_legacy_duplicate_entries() {
    with_clean_provider_test_env(|| {
        let provider = MultiProvider {
            anthropic: RwLock::new(None),
            openai: RwLock::new(None),
            copilot_api: RwLock::new(None),
            antigravity: RwLock::new(Some(test_antigravity_runtime())),
            gemini: RwLock::new(None),
            cursor: RwLock::new(None),
            claude_code: RwLock::new(None),
            bedrock: RwLock::new(None),
            openrouter: RwLock::new(None),
            openai_compatible_profiles: RwLock::new(std::collections::HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(None),
            active: RwLock::new(ActiveProvider::Antigravity),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: Some(ActiveProvider::Antigravity),
            catalog_scope: next_catalog_scope(),
            routes_memo: std::sync::Mutex::new(None),
            post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            account_failover: Default::default(),
        };

        let routes = provider.model_routes();
        assert!(routes.iter().any(|route| {
            route.provider == "Antigravity" && route.api_method == "https" && route.available
        }));
        assert!(
            !routes.iter().any(|route| {
                route.provider == "Antigravity" && route.api_method == "antigravity"
            }),
            "legacy duplicate antigravity routes should not be emitted: {:?}",
            routes
        );
    });
}

#[test]
fn test_summarize_model_catalog_refresh_ignores_display_only_age_suffix_changes() {
    let summary = summarize_model_catalog_refresh(
        vec!["anthropic/claude-sonnet-4".to_string()],
        vec!["anthropic/claude-sonnet-4".to_string()],
        vec![ModelRoute {
            catalog_metadata: None,
            model: "anthropic/claude-sonnet-4".to_string(),
            provider: "Fireworks".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: "fast, 5m ago".to_string(),
            usage: None,
            cheapness: None,
        }],
        vec![ModelRoute {
            catalog_metadata: None,
            model: "anthropic/claude-sonnet-4".to_string(),
            provider: "Fireworks".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: "fast, 6m ago".to_string(),
            usage: None,
            cheapness: None,
        }],
    );

    assert_eq!(
        summary.routes_changed, 0,
        "age-only detail churn should be ignored"
    );
}

#[test]
fn test_summarize_model_catalog_refresh_still_counts_meaningful_detail_changes() {
    let summary = summarize_model_catalog_refresh(
        vec!["anthropic/claude-sonnet-4".to_string()],
        vec!["anthropic/claude-sonnet-4".to_string()],
        vec![ModelRoute {
            catalog_metadata: None,
            model: "anthropic/claude-sonnet-4".to_string(),
            provider: "Fireworks".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: "fast, 5m ago".to_string(),
            usage: None,
            cheapness: None,
        }],
        vec![ModelRoute {
            catalog_metadata: None,
            model: "anthropic/claude-sonnet-4".to_string(),
            provider: "Fireworks".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: "cached, 6m ago".to_string(),
            usage: None,
            cheapness: None,
        }],
    );

    assert_eq!(summary.routes_changed, 1);
}

fn with_gemini_hot_init(f: impl FnOnce(MultiProvider)) {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _enter = runtime.enter();
        let _google = OrEnvVarGuard::remove("GOOGLE_API_KEY");
        let _key = OrEnvVarGuard::remove("GEMINI_API_KEY");
        let _force = OrEnvVarGuard::remove("JCODE_GEMINI_FORCE_OAUTH");
        external::register_external_provider(external::GEMINI_RUNTIME, || {
            Arc::new(StubExternalRuntime::new(
                "gemini",
                "Gemini",
                auth::gemini::resolved_credential().gemini_api_method(),
                &["gemini-2.5-pro", "gemini-future"],
            ))
        });

        crate::env::set_var("OPENROUTER_API_KEY", "test-openrouter-key");
        crate::env::set_var("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
        crate::env::set_var(
            "JCODE_OPENROUTER_API_BASE",
            "https://compat.example.test/v1",
        );
        f(test_multi_provider_with_openrouter(
            test_openrouter_runtime().unwrap(),
        ));
    });
}

#[test]
fn test_on_auth_changed_hot_initializes_gemini_key_and_applies_picker_selection() {
    with_gemini_hot_init(|provider| {
        auth::gemini::save_api_key("test-gemini-key").unwrap();
        for policy in [
            r#"hidden_providers = ["gemini"]"#,
            "gemini_force_oauth = true",
        ] {
            write_provider_config(policy);
            provider.on_auth_changed();
            assert!(provider.gemini_provider().is_none());
            assert!(MultiProvider::new_fast().gemini_provider().is_none());
        }

        write_provider_config("");
        provider.on_auth_changed_preserve_current_provider();
        let route = provider
            .model_routes()
            .into_iter()
            .find(|route| {
                route.provider == "Gemini" && route.model == "gemini-future" && route.available
            })
            .expect("hot-initialized Gemini key route");
        assert_eq!(route.api_method, "gemini-api-key");
        let selection = RouteSelection::from_model_route(&route);
        assert_eq!(selection.routed_model_spec(), "gemini:gemini-future");
        provider.set_model(&route.model).unwrap();
        assert_eq!(provider.active_provider(), ActiveProvider::OpenRouter);
        provider.set_route_selection(&selection).unwrap();
        assert_eq!(provider.active_provider(), ActiveProvider::Gemini);
        assert_eq!(provider.model(), "gemini-future");
    });
}

#[test]
fn test_on_auth_changed_hot_initializes_gemini_oauth() {
    with_gemini_hot_init(|provider| {
        auth::gemini::save_tokens(&auth::gemini::GeminiTokens {
            access_token: "test-access-token".to_string(),
            refresh_token: "test-refresh-token".to_string(),
            expires_at: i64::MAX,
            email: None,
        })
        .expect("save test Gemini auth");
        provider.on_auth_changed();
        assert!(provider.gemini_provider().is_some());
        assert!(provider.model_routes().iter().any(|route| {
            route.provider == "Gemini" && route.api_method == "code-assist-oauth" && route.available
        }));
    });
}

#[test]
fn test_on_auth_changed_hot_initializes_cursor_and_marks_routes_available() {
    with_clean_provider_test_env(|| {
        with_env_var("CURSOR_API_KEY", "cursor-test-key", || {
            crate::auth::AuthStatus::invalidate_cache();
            let runtime = enter_test_runtime();
            let _enter = runtime.enter();

            // The concrete Cursor runtime lives downstream in
            // jcode-provider-cursor-runtime; register the shared test stub
            // through the same composition-root registry the binary uses.
            external::register_external_provider(external::CURSOR_RUNTIME, || {
                test_cursor_runtime()
            });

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
                active: RwLock::new(ActiveProvider::Cursor),
                startup_notices: RwLock::new(Vec::new()),
                initial_provider: Some(ActiveProvider::Cursor),
                catalog_scope: next_catalog_scope(),
                routes_memo: std::sync::Mutex::new(None),
                post_auth_refreshes_pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                account_failover: Default::default(),
            };

            provider.on_auth_changed();

            assert!(provider.cursor.read().unwrap().is_some());
            assert!(provider.model_routes().iter().any(|route| {
                route.provider == "Cursor" && route.api_method == "cursor" && route.available
            }));
        })
    });
}
