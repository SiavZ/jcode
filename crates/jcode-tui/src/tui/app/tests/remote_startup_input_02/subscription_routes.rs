// Purpose: Exercise mixed, subscription-only and incorrectly labelled provider catalogs.
// Invariants: Respect entitlements, isolate subscription routes from local credentials and repair mislabelled routes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/subscription_routes.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: std [test]
use super::*;

#[test]
fn test_remote_jcode_subscription_catalog_is_not_augmented_with_local_auth_routes() {
    with_temp_jcode_home(|| {
        let previous_anthropic_key = jcode_env::var_os("ANTHROPIC_API_KEY");
        crate::env::set_var("ANTHROPIC_API_KEY", "sk-ant-test-key");
        crate::auth::AuthStatus::invalidate_cache();

        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name =
            Some(crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string());
        app.remote_available_entries = vec![
            "claude-opus-4-8".to_string(),
            "gpt-5.5".to_string(),
            "gpt-5.6-sol".to_string(),
        ];
        app.remote_model_options = vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "claude-opus-4-8".to_string(),
            provider: "Anthropic".to_string(),
            api_method: "claude-api".to_string(),
            available: true,
            detail: "stale cached route".to_string(),
            usage: None,
            cheapness: None,
        }];

        app.open_model_picker();

        match previous_anthropic_key {
            Some(value) => crate::env::set_var("ANTHROPIC_API_KEY", value),
            None => crate::env::remove_var("ANTHROPIC_API_KEY"),
        }
        crate::auth::AuthStatus::invalidate_cache();

        let expected = crate::subscription_catalog::curated_models()
            .iter()
            .filter(|model| crate::subscription_catalog::JcodeTier::Plus.allows(model.min_tier))
            .map(|model| model.id)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            expected,
            std::collections::BTreeSet::from([
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-sonnet-4-6",
                "claude-haiku-5-5",
                "gpt-6.1-sol",
            ])
        );
        assert_eq!(app.remote_model_options.len(), expected.len());
        assert!(app.remote_model_options.iter().all(|route| {
            route.provider == crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
                && route.api_method == crate::subscription_catalog::JCODE_ROUTE_API_METHOD
                && route.available
        }));
        assert_eq!(
            app.remote_model_options
                .iter()
                .map(|route| route.model.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            expected
        );
    });
}

#[test]
fn test_remote_mixed_catalog_keeps_jcode_subscription_separate_from_other_providers() {
    // The route count asserted here depends on `AuthStatus::check_fast()`,
    // which reads real credentials from the environment. Without isolation the
    // test observes whatever auth state a concurrently running test happens to
    // have set, so it intermittently found extra provider routes (20 not 5).
    // `with_temp_jcode_home` takes the shared env lock and points auth at an
    // empty home, which is what the sibling subscription-catalog test already
    // does for exactly this reason.
    with_temp_jcode_home(|| {
        crate::auth::AuthStatus::invalidate_cache();
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("Claude".to_string());
        app.remote_available_entries = vec![
            "claude-fable-5".to_string(),
            "claude-opus-4-8".to_string(),
            "gpt-5.5".to_string(),
            "gpt-5.6-sol".to_string(),
            "deepseek/deepseek-v4-pro".to_string(),
        ];
        app.remote_model_options = vec![
            crate::provider::ModelRoute {
                catalog_metadata: Default::default(),
                model: "claude-fable-5".to_string(),
                provider: "Anthropic".to_string(),
                api_method: "claude-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: Default::default(),
                model: "claude-opus-4-8".to_string(),
                provider: crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string(),
                api_method: crate::subscription_catalog::JCODE_ROUTE_API_METHOD.to_string(),
                available: true,
                detail: "managed subscription route".to_string(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: Default::default(),
                model: "gpt-5.5".to_string(),
                provider: crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string(),
                api_method: crate::subscription_catalog::JCODE_ROUTE_API_METHOD.to_string(),
                available: true,
                detail: "managed subscription route".to_string(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: Default::default(),
                model: "gpt-5.6-sol".to_string(),
                provider: crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string(),
                api_method: crate::subscription_catalog::JCODE_ROUTE_API_METHOD.to_string(),
                available: true,
                detail: "managed subscription route".to_string(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: Default::default(),
                model: "deepseek/deepseek-v4-pro".to_string(),
                provider: "auto".to_string(),
                api_method: "openrouter".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
        ];

        app.open_model_picker();

        assert_eq!(app.remote_model_options.len(), 5);
        let jcode_routes = app
            .remote_model_options
            .iter()
            .filter(|route| {
                route.provider == crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
                    && route.api_method == crate::subscription_catalog::JCODE_ROUTE_API_METHOD
            })
            .collect::<Vec<_>>();
        assert_eq!(jcode_routes.len(), 3);
        assert_eq!(
            jcode_routes
                .iter()
                .map(|route| route.model.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            std::collections::BTreeSet::from(["claude-opus-4-8", "gpt-5.5", "gpt-5.6-sol",])
        );
        assert!(app.remote_model_options.iter().any(|route| {
            route.model == "claude-fable-5"
                && route.provider == "Anthropic"
                && route.api_method == "claude-oauth"
        }));
        assert!(app.remote_model_options.iter().any(|route| {
            route.model == "deepseek/deepseek-v4-pro"
                && route.provider == "auto"
                && route.api_method == "openrouter"
        }));
        assert!(app.remote_model_options.iter().all(|route| {
            route.provider != crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
                || matches!(
                    route.model.as_str(),
                    "claude-opus-4-8" | "gpt-5.5" | "gpt-5.6-sol"
                )
        }));
    });
}

#[test]
fn test_remote_hydrated_catalog_adds_entitled_jcode_subscription_routes() {
    with_temp_jcode_home(|| {
        let previous_key = jcode_env::var_os(crate::subscription_catalog::JCODE_API_KEY_ENV);
        let previous_tier = jcode_env::var_os(crate::subscription_catalog::JCODE_TIER_ENV);
        crate::env::set_var(
            crate::subscription_catalog::JCODE_API_KEY_ENV,
            "jcode_test_subscription_key",
        );
        crate::env::set_var(crate::subscription_catalog::JCODE_TIER_ENV, "plus");

        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("OpenAI".to_string());
        app.remote_available_entries = vec![
            "claude-fable-5".to_string(),
            "claude-opus-4-8".to_string(),
            "gpt-5.5".to_string(),
            "gpt-5.6-sol".to_string(),
            "deepseek/deepseek-v4-pro".to_string(),
        ];
        app.remote_model_options = vec![
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "claude-opus-4-8".to_string(),
                provider: "Anthropic".to_string(),
                api_method: "claude-api".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-5.5".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-5.6-sol".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "deepseek/deepseek-v4-pro".to_string(),
                provider: "auto".to_string(),
                api_method: "openrouter".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
        ];

        app.open_model_picker();

        match previous_key {
            Some(value) => {
                crate::env::set_var(crate::subscription_catalog::JCODE_API_KEY_ENV, value)
            }
            None => crate::env::remove_var(crate::subscription_catalog::JCODE_API_KEY_ENV),
        }
        match previous_tier {
            Some(value) => crate::env::set_var(crate::subscription_catalog::JCODE_TIER_ENV, value),
            None => crate::env::remove_var(crate::subscription_catalog::JCODE_TIER_ENV),
        }

        let jcode_routes = app
            .remote_model_options
            .iter()
            .filter(|route| {
                route.provider == crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
                    && route.api_method == crate::subscription_catalog::JCODE_ROUTE_API_METHOD
            })
            .collect::<Vec<_>>();
        let expected = crate::subscription_catalog::curated_models()
            .iter()
            .filter(|model| crate::subscription_catalog::JcodeTier::Plus.allows(model.min_tier))
            .map(|model| model.id)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(jcode_routes.len(), expected.len());
        assert_eq!(
            jcode_routes
                .iter()
                .map(|route| route.model.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            expected
        );
        assert!(app.remote_model_options.iter().any(|route| {
            route.model == "claude-opus-4-8"
                && route.provider == "Anthropic"
                && route.api_method == "claude-api"
        }));
        assert!(app.remote_model_options.iter().any(|route| {
            route.model == "deepseek/deepseek-v4-pro"
                && route.provider == "auto"
                && route.api_method == "openrouter"
        }));
        assert!(app.remote_model_options.iter().all(|route| {
            route.provider != crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
                || crate::subscription_catalog::find_curated_model(&route.model).is_some_and(
                    |model| crate::subscription_catalog::JcodeTier::Plus.allows(model.min_tier),
                )
        }));
    });
}

#[test]
fn test_remote_non_jcode_catalog_repairs_poisoned_all_jcode_routes() {
    with_temp_jcode_home(|| {
        let previous_tier = jcode_env::var_os(crate::subscription_catalog::JCODE_TIER_ENV);
        crate::env::set_var(crate::subscription_catalog::JCODE_TIER_ENV, "plus");

        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("OpenAI".to_string());
        app.remote_available_entries = vec![
            "claude-haiku-5-5".to_string(),
            "claude-opus-5-5".to_string(),
            "claude-sonnet-5-5".to_string(),
            "gpt-6.1-sol".to_string(),
            "deepseek/deepseek-v4-pro".to_string(),
        ];
        app.remote_model_options = app
            .remote_available_entries
            .iter()
            .map(|model| crate::provider::ModelRoute {
                catalog_metadata: None,
                model: model.clone(),
                provider: crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME.to_string(),
                api_method: crate::subscription_catalog::JCODE_ROUTE_API_METHOD.to_string(),
                available: true,
                detail: "poisoned version 1 cache".to_string(),
                usage: None,
                cheapness: None,
            })
            .collect();

        app.open_model_picker();

        match previous_tier {
            Some(value) => crate::env::set_var(crate::subscription_catalog::JCODE_TIER_ENV, value),
            None => crate::env::remove_var(crate::subscription_catalog::JCODE_TIER_ENV),
        }

        let jcode_routes = app
            .remote_model_options
            .iter()
            .filter(|route| {
                route.provider == crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
                    && route.api_method == crate::subscription_catalog::JCODE_ROUTE_API_METHOD
            })
            .collect::<Vec<_>>();
        assert_eq!(
            jcode_routes
                .iter()
                .map(|route| route.model.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            std::collections::BTreeSet::from([
                "claude-opus-5-5",
                "claude-haiku-5-5",
                "claude-sonnet-5-5",
                "gpt-6.1-sol",
            ])
        );
        assert!(app.remote_model_options.iter().any(|route| {
            route.model == "deepseek/deepseek-v4-pro"
                && route.provider != crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
        }));
        assert!(app.remote_model_options.iter().all(|route| {
            route.provider != crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
                || matches!(
                    route.model.as_str(),
                    "claude-haiku-5-5" | "claude-opus-5-5" | "claude-sonnet-5-5" | "gpt-6.1-sol"
                )
        }));
    });
}
