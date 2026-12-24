// Purpose: Check service tiers, credential-scoped catalogs and startup hydration of the last good model list.
// Invariants: Tier filtering follows the request model. OAuth and different API keys must not overwrite one another’s catalog views.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_budget_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_notification.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_review.rs

#[test]
fn test_ultrafast_service_tier_round_trips_into_request_payload() {
    let _guard = jcode_base::storage::lock_test_env();
    for credentials in [api_key_creds("sk-ultrafast-test"), oauth_creds()] {
        let provider = OpenAIProvider::new(credentials);
        provider.model_service_tiers.write().unwrap().clear();
        for model in ["gpt-6-astra", "gpt-6.1-sol", "gpt-5.6-sol"] {
            // Avoid depending on the machine's cached account catalog.
            *provider.model.try_write().unwrap() = model.to_string();
            assert_eq!(
                provider.available_service_tiers(),
                vec!["priority", "ultrafast", "flex"]
            );
            for alias in ["ultrafast", "ultra", "Ultra-Fast"] {
                provider.set_service_tier(alias).unwrap();
                assert_eq!(provider.service_tier().as_deref(), Some("ultrafast"));
            }
            for is_chatgpt_mode in [false, true] {
                let request =
                    provider.response_request_for_model(model, &[], &[], "sys", is_chatgpt_mode);
                assert_eq!(request["service_tier"], serde_json::json!("ultrafast"));
            }
            let fork = provider.fork();
            assert_eq!(fork.service_tier().as_deref(), Some("ultrafast"));
            provider.set_service_tier("off").unwrap();
            assert_eq!(provider.service_tier(), None);
            assert_eq!(fork.service_tier().as_deref(), Some("ultrafast"));
            let request = provider.response_request_for_model(model, &[], &[], "sys", true);
            assert!(request.get("service_tier").is_none());
        }
        *provider.model.try_write().unwrap() = "gpt-5.5".to_string();
        assert_eq!(provider.available_service_tiers(), vec!["priority", "flex"]);
    }
}

#[test]
fn test_ultrafast_rejects_unsupported_models_and_filters_saved_or_retained_tiers() {
    let _guard = jcode_base::storage::lock_test_env();
    for credentials in [api_key_creds("sk-ultrafast-test"), oauth_creds()] {
        let provider = OpenAIProvider::new(credentials);
        provider.model_service_tiers.write().unwrap().clear();
        *provider.model.try_write().unwrap() = "gpt-5.5".to_string();
        provider.set_service_tier("priority").unwrap();
        for alias in ["ultrafast", "ultra", "ultra-fast"] {
            assert!(provider.set_service_tier(alias).is_err());
            assert_eq!(provider.service_tier().as_deref(), Some("priority"));
        }

        // Exercise exactly the normalized state a saved config override loads.
        *provider.service_tier.write().unwrap() = OpenAIProvider::load_service_tier(Some("ultra"));
        assert_eq!(provider.service_tier(), None);
        for is_chatgpt_mode in [false, true] {
            let request =
                provider.response_request_for_model("gpt-5.5", &[], &[], "sys", is_chatgpt_mode);
            assert!(request.get("service_tier").is_none());
        }

        *provider.model.try_write().unwrap() = "gpt-6.1-sol".to_string();
        assert_eq!(provider.service_tier().as_deref(), Some("ultrafast"));
        provider.set_service_tier("ultrafast").unwrap();
        // Gate against the actual request model, not only the selected model.
        let request = provider.response_request_for_model("gpt-5.5", &[], &[], "sys", false);
        assert!(request.get("service_tier").is_none());
        *provider.model.try_write().unwrap() = "gpt-5.5".to_string();
        assert_eq!(provider.service_tier(), None);
        *provider.model.try_write().unwrap() = "gpt-6.1-sol".to_string();
        let request = provider.response_request_for_model("gpt-6.1-sol", &[], &[], "sys", false);
        assert_eq!(request["service_tier"], "ultrafast");
        provider.set_service_tier("off").unwrap();
        assert_eq!(provider.service_tier(), None);
    }
}

#[test]
fn advertised_service_tiers_filter_selection_badge_and_actual_request_model() {
    let _guard = jcode_base::storage::lock_test_env();
    for credentials in [api_key_creds("sk-tier-metadata"), oauth_creds()] {
        let provider = OpenAIProvider::new(credentials);
        *provider.model.try_write().unwrap() = "gpt-6-astra".into();
        *provider.model_service_tiers.write().unwrap() = HashMap::from([
            ("gpt-6-astra".into(), vec!["priority".into()]),
            ("future-ultra".into(), vec!["ultrafast".into()]),
            ("empty-model".into(), vec![]),
        ]);
        *provider.service_tier.write().unwrap() = Some("ultrafast".into());
        assert_eq!(provider.service_tier(), None);
        assert_eq!(provider.available_service_tiers(), vec!["priority", "flex"]);
        assert!(provider.set_service_tier("ultra").is_err());
        for model in [
            "gpt-6-astra[1m]",
            "openai/gpt-6-astra",
            " OPENAI/GPT-6-ASTRA[1m] ",
        ] {
            *provider.model.try_write().unwrap() = model.into();
            assert_eq!(provider.service_tier(), None);
            assert_eq!(provider.available_service_tiers(), vec!["priority", "flex"]);
            assert!(provider.set_service_tier("ultra").is_err());
            assert!(
                provider
                    .response_request_for_model(model, &[], &[], "sys", true)
                    .get("service_tier")
                    .is_none()
            );
        }
        *provider.model.try_write().unwrap() = "gpt-6-astra".into();
        for chatgpt in [false, true] {
            let request =
                provider.response_request_for_model("gpt-6-astra", &[], &[], "sys", chatgpt);
            assert!(request.get("service_tier").is_none());
            let routing = openai_websocket_prewarm::routing_header(
                chatgpt,
                request.get("model").and_then(Value::as_str),
                request.get("service_tier").and_then(Value::as_str),
            );
            if chatgpt {
                assert_eq!(routing.unwrap().1, "model=gpt-6-astra");
            } else {
                assert!(routing.is_none());
            }
            // Explicit support overrides the legacy model-name allowlist.
            let request =
                provider.response_request_for_model("future-ultra", &[], &[], "sys", chatgpt);
            assert_eq!(request["service_tier"], "ultrafast");
        }
        *provider.model.try_write().unwrap() = "future-ultra".into();
        provider.set_service_tier("ultra").unwrap();
        assert_eq!(provider.service_tier().as_deref(), Some("ultrafast"));
        assert_eq!(
            provider.available_service_tiers(),
            vec!["ultrafast", "flex"]
        );
        assert!(provider.set_service_tier("priority").is_err());
        let fork = provider.fork();
        provider.model_service_tiers.write().unwrap().clear();
        assert_eq!(fork.service_tier().as_deref(), Some("ultrafast"));
        assert_eq!(provider.service_tier(), None);
        // Restore explicit empty metadata and verify flex is always exempt.
        provider
            .model_service_tiers
            .write()
            .unwrap()
            .insert("empty-model".into(), vec![]);
        *provider.model.try_write().unwrap() = "empty-model".into();
        assert_eq!(provider.available_service_tiers(), vec!["flex"]);
        assert!(provider.set_service_tier("priority").is_err());
        provider.set_service_tier("flex").unwrap();
        assert_eq!(provider.service_tier().as_deref(), Some("flex"));
        assert_eq!(
            provider.response_request_for_model("empty-model", &[], &[], "sys", true)["service_tier"],
            "flex"
        );
        // Missing/legacy metadata keeps priority and the old ultra allowlist.
        *provider.model.try_write().unwrap() = "gpt-6.1-sol".into();
        provider.set_service_tier("ultra").unwrap();
        assert_eq!(provider.service_tier().as_deref(), Some("ultrafast"));
        assert_eq!(
            provider.available_service_tiers(),
            vec!["priority", "ultrafast", "flex"]
        );
        assert_eq!(fork.service_tier().as_deref(), Some("ultrafast"));
    }
}

#[test]
fn service_tier_capability_refresh_only_for_unknown_oauth_metadata() {
    let _guard = jcode_base::storage::lock_test_env();
    for (credentials, expected) in [
        (oauth_creds(), true),
        (api_key_creds("sk-refresh-probe"), false),
    ] {
        let provider = OpenAIProvider::new(credentials);
        provider.model_service_tiers.write().unwrap().clear();
        *provider.model.try_write().unwrap() = "gpt-6-astra[1m]".into();
        assert_eq!(provider.model_capabilities_need_refresh(), expected);
        {
            let _credentials = provider.credentials.try_write().unwrap();
            assert!(
                !provider.model_capabilities_need_refresh(),
                "sync probe must not wait for credentials"
            );
        }
        provider
            .model_service_tiers
            .write()
            .unwrap()
            .insert("gpt-6-astra".into(), vec![]);
        for model in ["gpt-6-astra", "gpt-6-astra[1m]", "openai/gpt-6-astra"] {
            *provider.model.try_write().unwrap() = model.into();
            assert!(
                !provider.model_capabilities_need_refresh(),
                "known empty metadata is not missing"
            );
        }
        *provider.model.try_write().unwrap() = "gpt-6.1-sol".into();
        assert_eq!(provider.model_capabilities_need_refresh(), expected);
        provider.browser_only.store(true, AtomicOrdering::Release);
        assert!(!provider.model_capabilities_need_refresh());
    }
}

fn api_key_creds(key: &str) -> CodexCredentials {
    CodexCredentials {
        access_token: key.to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    }
}

fn oauth_creds() -> CodexCredentials {
    CodexCredentials {
        access_token: "oauth-access".to_string(),
        refresh_token: "oauth-refresh".to_string(),
        id_token: None,
        account_id: Some("acct".to_string()),
        expires_at: None,
    }
}

/// Regression: the ChatGPT/Codex OAuth catalog and the platform API-key
/// catalog used to share one per-account scope. Whichever refresh landed last
/// overwrote the other, so selecting `openai-api:<api-only model>` failed with
/// "Unsupported OpenAI model" right after an OAuth catalog refresh.
#[test]
fn oauth_catalog_refresh_does_not_clobber_api_key_catalog() {
    let _guard = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    jcode_base::auth::codex::set_active_account_override(Some("split-scope".to_string()));

    let api = OpenAIProvider::new(api_key_creds("sk-split-scope-test"));
    let oauth = OpenAIProvider::new(oauth_creds());
    let api_scope = api.catalog_scope();
    let oauth_scope = oauth.catalog_scope();
    assert_ne!(api_scope, oauth_scope);
    assert!(
        !api_scope.contains("sk-split-scope-test"),
        "raw key leaked into scope"
    );

    // API-key refresh lists an API-only model, then an OAuth refresh lands.
    jcode_base::provider::populate_account_models_for_scope(
        &api_scope,
        vec!["gpt-5.5".into(), "gpt-split-api-only".into()],
    );
    jcode_base::provider::populate_account_models_for_scope(
        &oauth_scope,
        vec!["gpt-5.5".into(), "gpt-split-oauth-only".into()],
    );

    api.set_model("gpt-split-api-only")
        .expect("API-key runtime must validate against its own catalog");
    let err = api
        .set_model("gpt-split-oauth-only")
        .unwrap_err()
        .to_string();
    assert!(err.contains("Unsupported OpenAI model"), "{err}");

    oauth
        .set_model("gpt-split-oauth-only")
        .expect("OAuth runtime must validate against its own catalog");
    let err = oauth
        .set_model("gpt-split-api-only")
        .unwrap_err()
        .to_string();
    assert!(err.contains("Unsupported OpenAI model"), "{err}");

    // A runtime unavailability marker on one route must not hide the model on
    // the other route.
    jcode_base::provider::record_model_unavailable_for_scope(&oauth_scope, "gpt-5.5", "denied");
    assert!(api.set_model("gpt-5.5").is_ok());

    jcode_base::auth::codex::set_active_account_override(None);
}

#[test]
fn openai_api_key_scope_is_per_key() {
    let a = OpenAIProvider::catalog_scope_for(&api_key_creds("sk-key-a"));
    let b = OpenAIProvider::catalog_scope_for(&api_key_creds("sk-key-b"));
    assert_ne!(a, b);
    assert_eq!(
        a,
        OpenAIProvider::catalog_scope_for(&api_key_creds(" sk-key-a "))
    );
}

#[test]
fn startup_uses_scoped_named_frontier_catalog_and_preserves_explicit_override() {
    let _guard = jcode_base::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let _model = EnvVarGuard::remove("JCODE_OPENAI_MODEL");
    let credentials = CodexCredentials {
        access_token: "startup-named-frontier-test".into(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    };
    let scope = OpenAIProvider::catalog_scope_for(&credentials);
    jcode_base::provider::populate_account_models_for_scope(
        &scope,
        vec![
            "gpt-6.1-sol".into(),
            "gpt-6.2-astra".into(),
            "gpt-99-mini".into(),
        ],
    );
    jcode_base::provider::populate_account_models_for_scope(
        "unrelated-startup-frontier-credential",
        vec!["gpt-99-aurora".into()],
    );
    let provider = OpenAIProvider::new(credentials.clone());
    assert_eq!(provider.model(), "gpt-6.2-astra");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    assert_eq!(runtime.block_on(provider.model_id()), "gpt-6.2-astra");
    let _explicit = EnvVarGuard::set("JCODE_OPENAI_MODEL", "gpt-6.1-sol");
    let provider = OpenAIProvider::new(credentials);
    assert_eq!(provider.model(), "gpt-6.1-sol");
    assert_eq!(runtime.block_on(provider.model_id()), "gpt-6.1-sol");
}

#[test]
fn startup_hydrates_last_good_disk_catalog_before_selecting_default() {
    let _guard = jcode_base::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let _model = EnvVarGuard::remove("JCODE_OPENAI_MODEL");
    let credentials = CodexCredentials {
        access_token: "startup-disk-named-frontier-test".into(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    };
    let scope = OpenAIProvider::catalog_scope_for(&credentials);
    let store = serde_json::json!({"scopes": {scope: {
        "models": ["gpt-6.1-sol", "gpt-42.7-aurora"],
        "context_limits": {},
        // Deliberately stale. Last-good discovery must not regress to the
        // bundled default while refresh is offline or still pending.
        "observed_at_unix_secs": 1,
    }}});
    let path = jcode_base::storage::app_config_dir()
        .unwrap()
        .join("openai_model_catalog_cache.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_vec(&store).unwrap()).unwrap();
    let provider = OpenAIProvider::new(credentials);
    assert_eq!(provider.model(), "gpt-42.7-aurora");
}
