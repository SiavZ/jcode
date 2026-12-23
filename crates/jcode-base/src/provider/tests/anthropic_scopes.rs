// Purpose: Exercise scoped Claude refresh, persistence, reasoning limits and full and simplified route builders.
// Invariants: Catalogs cannot grant access across credentials. Retain the previous successful snapshot after an empty response.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/anthropic_scopes.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes_claude_code.rs
// ├── crates/jcode-base/src/provider/model_catalog_refresh.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_anthropic_catalog_scopes_isolate_routes_accounts_and_api_keys() {
    with_clean_provider_test_env(|| {
        crate::env::set_var("ANTHROPIC_API_KEY", "catalog-key-a");
        crate::auth::claude::set_active_account_override(Some("catalog-oauth-a".into()));
        let api = anthropic_catalog_scope_for_route(false);
        let oauth = anthropic_catalog_scope_for_route(true);
        let endpoint_vars = ["JCODE_ANTHROPIC_API_BASE", "ANTHROPIC_BASE_URL"];
        let saved = endpoint_vars.map(|key| (key, jcode_env::var_os(key)));
        crate::env::set_var("JCODE_ANTHROPIC_API_BASE", "http://127.0.0.1:32011/v1");
        let gateway_a = anthropic_catalog_scope_for_route(false);
        let future = models::parse_anthropic_model_catalog(&serde_json::json!({
            "data": [{"type": "model", "id": "claude-endpoint-future-2099", "display_name": "Future", "created_at": "2099-01-01T00:00:00Z"}],
            "has_more": false
        }));
        populate_anthropic_models_for_scope(&gateway_a, future.available_models);
        let mut auth = crate::auth::AuthStatus::default();
        auth.anthropic.has_api_key = true;
        let mut routes = Vec::new();
        append_simplified_anthropic_model_routes(&mut routes, "claude-endpoint-future-2099", &auth);
        assert!(routes[0].available);
        assert!(
            models::known_anthropic_model_ids()
                .contains(&"claude-endpoint-future-2099".to_string())
        );
        crate::env::set_var("JCODE_ANTHROPIC_API_BASE", "http://127.0.0.1:32012/v1");
        assert_ne!(anthropic_catalog_scope_for_route(false), gateway_a);
        routes.clear();
        append_simplified_anthropic_model_routes(&mut routes, "claude-endpoint-future-2099", &auth);
        assert!(!routes[0].available);
        assert!(
            !models::known_anthropic_model_ids()
                .contains(&"claude-endpoint-future-2099".to_string())
        );
        for (key, value) in saved {
            match value {
                Some(value) => crate::env::set_var(key, value),
                None => crate::env::remove_var(key),
            }
        }
        assert_eq!(anthropic_catalog_scope_for_route(false), api);
        assert_ne!(api, oauth);
        assert!(!api.contains("catalog-key-a"));
        populate_anthropic_models_for_scope(&api, vec!["claude-api-exclusive".into()]);
        populate_anthropic_models_for_scope(&oauth, vec!["claude-oauth-exclusive".into()]);
        assert_eq!(
            cached_anthropic_model_ids_for_scope(&api).unwrap(),
            vec!["claude-api-exclusive"]
        );
        assert_eq!(
            cached_anthropic_model_ids_for_scope(&oauth).unwrap(),
            vec!["claude-oauth-exclusive"]
        );
        assert!(!anthropic_oauth_route_availability("claude-api-exclusive").0);
        assert!(!anthropic_api_key_route_availability("claude-oauth-exclusive").0);
        assert!(anthropic_api_key_route_availability("claude-api-exclusive").0);
        assert!(anthropic_oauth_route_availability("claude-oauth-exclusive").0);

        crate::env::set_var("ANTHROPIC_API_KEY", "catalog-key-b");
        assert_ne!(anthropic_catalog_scope_for_route(false), api);
        assert!(
            cached_anthropic_model_ids_for_scope(&anthropic_catalog_scope_for_route(false))
                .is_none()
        );
        assert_eq!(anthropic_catalog_scope_for_route(true), oauth);
        crate::auth::claude::set_active_account_override(Some("catalog-oauth-b".into()));
        assert_ne!(anthropic_catalog_scope_for_route(true), oauth);
        crate::env::set_var("ANTHROPIC_AUTH_TOKEN", "catalog-auth-token");
        let token_scope = anthropic_catalog_scope_for_route(false);
        crate::env::set_var("ANTHROPIC_API_KEY", "catalog-key-c");
        assert_eq!(anthropic_catalog_scope_for_route(false), token_scope);
    });
}

#[test]
fn test_anthropic_catalog_refresh_scopes_retry_and_empty_retention() {
    with_clean_provider_test_env(|| {
        let api = "api-key::refresh-test";
        let oauth = "oauth::refresh-test";
        assert!(begin_anthropic_model_catalog_refresh_for_scope(api));
        assert!(!begin_anthropic_model_catalog_refresh_for_scope(api));
        assert!(begin_anthropic_model_catalog_refresh_for_scope(oauth));
        finish_anthropic_model_catalog_refresh_for_scope(api);
        // A failed fetch releases in-flight but remains retry-throttled.
        assert!(!begin_anthropic_model_catalog_refresh_for_scope(api));
        populate_anthropic_models_for_scope(oauth, vec!["claude-cached-success".into()]);
        finish_anthropic_model_catalog_refresh_for_scope(oauth);
        assert!(!should_refresh_anthropic_model_catalog_for_scope(oauth));
        // Empty or failed discovery must not erase a previously useful snapshot.
        populate_anthropic_models_for_scope(oauth, Vec::new());
        assert_eq!(
            cached_anthropic_model_ids_for_scope(oauth).unwrap(),
            vec!["claude-cached-success"]
        );
        assert!(begin_anthropic_model_catalog_refresh_for_scope(
            "oauth::different-account"
        ));
    });
}

#[test]
fn saved_claude_accounts_each_discover_future_models_without_being_active() {
    with_clean_provider_test_env(|| {
        for label in ["claude-otter", "claude-fox", "claude-panda"] {
            crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
                record_id: None,
                label: label.into(),
                access: format!("access-{label}"),
                refresh: format!("refresh-{label}"),
                expires: i64::MAX,
                email: None,
                subscription_type: Some("max".into()),
                scopes: Vec::new(),
            })
            .unwrap();
        }
        let runtime = enter_test_runtime();
        let fetched = std::sync::Mutex::new(Vec::new());
        let refresh = |force: bool, model: &'static str| {
            runtime.block_on(models::refresh_saved_anthropic_model_catalogs_with(
                "oauth::claude-otter",
                force,
                |label| {
                    fetched.lock().unwrap().push(label.clone());
                    async move {
                        anyhow::ensure!(label != "claude-panda", "offline");
                        Ok(models::parse_anthropic_model_catalog(&serde_json::json!({
                            "data": [{"type": "model", "id": model, "display_name": "Future",
                                "created_at": "2099-01-01T00:00:00Z", "max_input_tokens": 1000000}],
                            "has_more": false
                        })))
                    }
                },
            ));
            std::mem::take(&mut *fetched.lock().unwrap())
        };
        let settings = crate::config::ClaudeCodeConfig {
            jcode_accounts: vec![
                "claude-otter".into(),
                "claude-fox".into(),
                "claude-panda".into(),
            ],
            ..Default::default()
        };
        let accounts_offering = |model: &str| -> Vec<String> {
            catalog_routes::claude_code_routes_for(&settings, |_| vec![model.to_string()])
                .into_iter()
                .filter(|route| {
                    route.model == model && route.available && route.api_method != "claude-code"
                })
                .map(|route| route.api_method)
                .collect()
        };

        populate_anthropic_models_for_scope("oauth::claude-panda", vec!["claude-last-good".into()]);
        assert!(should_refresh_saved_anthropic_model_catalogs());
        assert!(accounts_offering("claude-future-2099").is_empty());

        // The runtime's own account is left to the runtime; a fresh one is skipped.
        assert_eq!(refresh(false, "claude-future-2099"), ["claude-fox"]);
        assert_eq!(
            accounts_offering("claude-future-2099"),
            ["claude-code:claude-fox"]
        );

        // An explicit refresh ignores freshness. A failure keeps the last good list.
        assert_eq!(
            refresh(true, "claude-future-2100"),
            ["claude-fox", "claude-panda"]
        );
        assert_eq!(
            accounts_offering("claude-future-2100"),
            ["claude-code:claude-fox"]
        );
        assert!(accounts_offering("claude-future-2099").is_empty());
        assert_eq!(
            accounts_offering("claude-last-good"),
            ["claude-code:claude-panda"]
        );
    });
}

#[test]
fn test_anthropic_catalog_scoped_persistence_ttl_and_models_updated() {
    with_clean_provider_test_env(|| {
        let api = "api-key::disk-scoped-test";
        let oauth = "oauth::disk-scoped-test";
        let catalog = |model: &str| AnthropicModelCatalog {
            available_models: vec![model.into()],
            context_limits: Default::default(),
        };
        persist_anthropic_model_catalog_for_scope(api, &catalog("claude-disk-api"));
        persist_anthropic_model_catalog_for_scope(oauth, &catalog("claude-disk-oauth"));
        assert_eq!(
            cached_anthropic_model_ids_for_scope(api).unwrap(),
            vec!["claude-disk-api"]
        );
        assert_eq!(
            cached_anthropic_model_ids_for_scope(oauth).unwrap(),
            vec!["claude-disk-oauth"]
        );
        assert!(!begin_anthropic_model_catalog_refresh_for_scope(api));
        assert!(!begin_anthropic_model_catalog_refresh_for_scope(oauth));

        // Backdate only API's persisted observation beyond the 30-minute TTL.
        let path = crate::storage::app_config_dir()
            .unwrap()
            .join("anthropic_model_catalog_cache.json");
        let mut store: serde_json::Value = crate::storage::read_json(&path).unwrap();
        store["scopes"][api]["observed_at_unix_secs"] = serde_json::json!(1);
        crate::storage::write_json(&path, &store).unwrap();
        models::reset_model_catalog_services_for_tests();
        assert!(begin_anthropic_model_catalog_refresh_for_scope(api));
        assert!(!begin_anthropic_model_catalog_refresh_for_scope(oauth));
        assert_eq!(
            cached_anthropic_model_ids_for_scope(api).unwrap(),
            vec!["claude-disk-api"]
        );
        finish_anthropic_model_catalog_refresh_for_scope(api);

        crate::bus::reset_models_updated_publish_state_for_tests();
        let mut events = crate::bus::Bus::global().subscribe();
        populate_anthropic_models_for_scope(api, vec!["claude-newly-discovered".into()]);
        assert!(matches!(
            events.try_recv(),
            Ok(crate::bus::BusEvent::ModelsUpdated)
        ));
        assert_eq!(
            cached_anthropic_model_ids_for_scope(oauth).unwrap(),
            vec!["claude-disk-oauth"]
        );
    });
}

#[test]
fn test_anthropic_simplified_routes_are_api_first_and_scope_aware() {
    with_clean_provider_test_env(|| {
        let mut auth = crate::auth::AuthStatus::default();
        let mut routes = Vec::new();
        append_simplified_anthropic_model_routes(&mut routes, "claude-future", &auth);
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].api_method, "claude-api");
        assert_eq!(routes[0].detail, "no API key");
        assert_eq!(routes[1].detail, "no Claude login");
        assert!(routes.iter().all(|route| !route.available));
        auth.anthropic.has_api_key = true;
        auth.anthropic.has_oauth = true;
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(false),
            vec!["claude-future".into()],
        );
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(true),
            vec!["claude-other".into()],
        );
        routes.clear();
        append_simplified_anthropic_model_routes(&mut routes, "claude-future", &auth);
        assert!(routes[0].available);
        assert!(!routes[1].available);
        assert_eq!(routes[1].detail, "not in OAuth model catalog");
    });
}

#[test]
fn test_anthropic_api_long_context_not_gated_by_oauth_extra_usage() {
    with_clean_provider_test_env(|| {
        assert_eq!(
            anthropic_api_key_route_availability("claude-opus-4-6[1m]"),
            (true, String::new())
        );
    });
}

#[test]
fn test_anthropic_full_routes_use_each_routes_own_catalog() {
    with_clean_provider_test_env(|| {
        let provider = test_multi_provider_with_cursor();
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(false),
            vec!["claude-api-only".into()],
        );
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(true),
            vec!["claude-oauth-only".into()],
        );
        let mut routes = Vec::new();
        catalog_routes::append_anthropic_routes(&provider, &mut routes, true, true);
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].model, "claude-api-only");
        assert_eq!(routes[0].api_method, "claude-api");
        assert_eq!(routes[1].model, "claude-oauth-only");
        assert_eq!(routes[1].api_method, "claude-oauth");
        assert!(routes.iter().all(|route| route.available));
    });
}

#[test]
fn test_anthropic_api_discovery_does_not_advertise_unverified_oauth_model() {
    with_clean_provider_test_env(|| {
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(false),
            vec!["claude-future-api-only".into()],
        );
        assert!(anthropic_api_key_route_availability("claude-future-api-only").0);
        // No OAuth snapshot at all is not permission to borrow API IDs.
        assert!(!anthropic_oauth_route_availability("claude-future-api-only").0);
    });
}

fn configure_catalog_pro_account() {
    let label = "claude-otter";
    let mut auth = crate::auth::claude::JcodeAuthFile::default();
    auth.anthropic_accounts = vec![crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: label.into(),
        access: "catalog-test-access".into(),
        refresh: "catalog-test-refresh".into(),
        expires: 4_102_444_800_000,
        email: None,
        subscription_type: Some("pro".into()),
        scopes: vec![],
    }];
    auth.active_anthropic_account = Some(label.into());
    crate::auth::claude::save_auth_file(&auth).unwrap();
    crate::auth::claude::set_active_account_override(Some(label.into()));
    assert!(!crate::auth::claude::is_max_subscription());
}

#[test]
fn test_anthropic_pro_explicit_oauth_catalog_wins_in_both_pickers() {
    with_clean_provider_test_env(|| {
        configure_catalog_pro_account();
        let model = "claude-opus-5-5";
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(true),
            vec![model.into()],
        );
        let mut auth = crate::auth::AuthStatus::default();
        auth.anthropic.has_oauth = true;
        let mut simplified = Vec::new();
        append_simplified_anthropic_model_routes(&mut simplified, model, &auth);
        let oauth = simplified
            .iter()
            .find(|r| r.api_method == "claude-oauth")
            .unwrap();
        assert!(oauth.available);
        assert!(oauth.detail.is_empty());
        let provider = test_multi_provider_with_cursor();
        let mut full = Vec::new();
        catalog_routes::append_anthropic_routes(&provider, &mut full, true, false);
        assert!(
            full.iter()
                .any(|r| r.model == model && r.api_method == "claude-oauth" && r.available)
        );
    });
}

#[test]
fn test_anthropic_pro_api_catalog_cannot_override_oauth_absence() {
    with_clean_provider_test_env(|| {
        configure_catalog_pro_account();
        let model = "claude-opus-5-5";
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(false),
            vec![model.into()],
        );
        // API discovery must not bypass the no-OAuth-cache legacy heuristic.
        assert_eq!(
            anthropic_oauth_route_availability(model),
            (false, "requires Max subscription".into())
        );
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(true),
            vec!["claude-sonnet-4-6".into()],
        );
        assert_eq!(
            anthropic_oauth_route_availability(model),
            (false, "not in OAuth model catalog".into())
        );
        assert!(anthropic_api_key_route_availability(model).0);
        let mut auth = crate::auth::AuthStatus::default();
        auth.anthropic.has_api_key = true;
        auth.anthropic.has_oauth = true;
        let mut routes = Vec::new();
        append_simplified_anthropic_model_routes(&mut routes, model, &auth);
        assert!(
            routes
                .iter()
                .any(|r| r.api_method == "claude-api" && r.available)
        );
        assert!(
            routes
                .iter()
                .any(|r| r.api_method == "claude-oauth" && !r.available)
        );
        let provider = test_multi_provider_with_cursor();
        routes.clear();
        catalog_routes::append_anthropic_routes(&provider, &mut routes, true, true);
        assert!(
            !routes
                .iter()
                .any(|r| r.model == model && r.api_method == "claude-oauth")
        );
    });
}

#[test]
fn test_anthropic_discovered_oauth_model_still_requires_login_in_both_pickers() {
    with_clean_provider_test_env(|| {
        let model = "claude-opus-5-5";
        populate_anthropic_models_for_scope(
            &anthropic_catalog_scope_for_route(true),
            vec![model.into()],
        );
        let mut routes = Vec::new();
        append_simplified_anthropic_model_routes(
            &mut routes,
            model,
            &crate::auth::AuthStatus::default(),
        );
        let oauth = routes
            .iter()
            .find(|r| r.api_method == "claude-oauth")
            .unwrap();
        assert!(!oauth.available);
        assert_eq!(oauth.detail, "no Claude login");
        let provider = test_multi_provider_with_cursor();
        routes.clear();
        catalog_routes::append_anthropic_routes(&provider, &mut routes, false, false);
        let oauth = routes
            .iter()
            .find(|r| r.model == model && r.api_method == "claude-oauth")
            .unwrap();
        assert!(!oauth.available);
        assert_eq!(oauth.detail, "no Claude login");
    });
}

#[test]
fn test_anthropic_pro_no_catalog_and_explicit_long_context_keep_legacy_gates() {
    with_clean_provider_test_env(|| {
        configure_catalog_pro_account();
        let scope = anthropic_catalog_scope_for_route(true);
        assert!(cached_anthropic_model_ids_for_scope(&scope).is_none());
        assert_eq!(
            anthropic_oauth_route_availability("claude-opus-5-5"),
            (false, "requires Max subscription".into())
        );
        let model = "claude-opus-4-6[1m]";
        populate_anthropic_models_for_scope(&scope, vec![model.into()]);
        let expected = if crate::usage::has_extra_usage() {
            (true, String::new())
        } else {
            (false, "requires extra usage".into())
        };
        assert_eq!(anthropic_oauth_route_availability(model), expected);
    });
}
