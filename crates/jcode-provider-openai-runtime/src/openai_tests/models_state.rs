// Purpose: Exercise scoped future models and browser-only routes in switching and display lists.
// Invariants: Browser routes bypass the API catalog while a browser-only provider rejects native API models.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/models_state.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]

#[test]
fn chatgpt_web_runtime_classifies_all_safe_web_model_routes() {
    for model in ["gpt-6[web]", "gpt-5.6-sol[web]", "gpt-5.5[web]"] {
        assert!(
            is_chatgpt_web_model(model),
            "missing browser routing for {model}"
        );
    }
    for model in ["gpt-6", "gpt-5.6-sol", "gpt-6[web]/../", "[web]"] {
        assert!(
            !is_chatgpt_web_model(model),
            "unsafe or API route accepted: {model}"
        );
    }
}

#[test]
fn test_openai_supports_codex_models() {
    let _guard = jcode_base::storage::lock_test_env();
    jcode_base::auth::codex::set_active_account_override(Some(
        "openai-supports-codex-models".to_string(),
    ));
    let home = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let _model = EnvVarGuard::remove("JCODE_OPENAI_MODEL");

    let creds = CodexCredentials {
        access_token: "catalog-codex-models-test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    };

    let provider = OpenAIProvider::new(creds);
    // Model validation uses the loaded credential's catalog, not the active
    // account's generic slot. Seed exactly that scope under an isolated home.
    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec![
            "gpt-5.6-sol".to_string(),
            "gpt-5.1-codex".to_string(),
            "gpt-5.1-codex-mini".to_string(),
            "gpt-5.2-codex".to_string(),
        ],
    );
    assert!(provider.available_models().contains(&"gpt-5.2-codex"));
    assert!(provider.available_models().contains(&"gpt-5.1-codex-mini"));
    assert!(provider.available_models().contains(&"gpt-5.6-sol"));

    provider.set_model("gpt-5.6-sol").unwrap();
    assert_eq!(provider.model(), "gpt-5.6-sol");

    provider.set_model("gpt-5.1-codex").unwrap();
    assert_eq!(provider.model(), "gpt-5.1-codex");

    provider.set_model("gpt-5.1-codex-mini").unwrap();
    assert_eq!(provider.model(), "gpt-5.1-codex-mini");
}

#[test]
fn test_openai_switching_models_include_dynamic_catalog_entries() {
    let _guard = jcode_base::storage::lock_test_env();
    let dynamic_model = "gpt-5.9-switching-test";
    jcode_base::auth::codex::set_active_account_override(Some("switching-test".to_string()));

    let provider = OpenAIProvider::new(CodexCredentials {
        access_token: "test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    });
    // The catalog is scoped to the credential the runtime holds.
    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec!["gpt-5.4".to_string(), dynamic_model.to_string()],
    );

    let models = provider.available_models_for_switching();
    assert!(models.contains(&"gpt-5.4".to_string()));
    assert!(models.contains(&dynamic_model.to_string()));

    jcode_base::auth::codex::set_active_account_override(None);
}

#[test]
fn test_openai_scoped_future_model_is_available_for_switching_and_display() {
    let _guard = jcode_base::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let _model = EnvVarGuard::remove("JCODE_OPENAI_MODEL");
    let future_model = "gpt-99.7-future";

    let provider = OpenAIProvider::new(CodexCredentials {
        access_token: "scoped-future-model-route-test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    });
    // Populate only the held credential's catalog: a future release must not
    // need an entry in the compiled fallback list to reach either picker API.
    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec![future_model.to_string()],
    );

    let switching = provider.available_models_for_switching();
    let display = provider.available_models_display();
    assert!(
        switching.iter().any(|model| model == future_model)
            && display.iter().any(|model| model == future_model),
        "scoped future model must reach switching and display: switching={switching:?}, display={display:?}"
    );
    provider.set_model(future_model).unwrap();
    assert_eq!(provider.model(), future_model);
}

#[test]
fn test_chatgpt_web_model_bypasses_live_api_catalog() {
    let _guard = jcode_base::storage::lock_test_env();
    // Observed web availability persists, so never read the real catalog.
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    jcode_base::auth::codex::set_active_account_override(Some("web-model-test".to_string()));
    let _model = EnvVarGuard::set("JCODE_OPENAI_MODEL", CHATGPT_WEB_MODEL);

    let provider = OpenAIProvider::new(CodexCredentials {
        access_token: "catalog-web-model-test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    });
    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec!["gpt-5.6-sol".to_string()],
    );

    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec!["gpt-5.6-sol".to_string()],
    );
    assert_eq!(provider.model(), CHATGPT_WEB_MODEL);
    assert_eq!(provider.transport().as_deref(), Some("browser"));
    assert!(
        !provider
            .available_models_for_switching()
            .contains(&CHATGPT_WEB_MODEL.to_string()),
        "An unobserved legacy web model must not be advertised as available"
    );
    provider.set_model("gpt-5.6-sol").unwrap();
    provider.set_model(CHATGPT_WEB_MODEL).unwrap();
    assert_eq!(provider.model(), CHATGPT_WEB_MODEL);
}

#[test]
fn test_chatgpt_browser_only_runtime_rejects_api_models_and_uses_local_compaction() {
    let _guard = jcode_base::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());
    let provider = OpenAIProvider::new_browser_only();

    assert_eq!(provider.model(), CHATGPT_WEB_MODEL);
    assert!(provider.available_models().is_empty());
    assert!(
        !provider
            .available_models_for_switching()
            .contains(&CHATGPT_WEB_MODEL.to_string())
    );
    for model in ["gpt-6[web]", "gpt-5.6-sol[web]", "gpt-5.5[web]"] {
        provider.set_model(model).unwrap();
        assert_eq!(provider.transport().as_deref(), Some("browser"));
    }
    assert!(provider.supports_compaction());
    assert!(provider.uses_jcode_compaction());
    assert_eq!(provider.available_transports(), vec!["browser"]);
    provider.set_transport("browser").unwrap();
    assert!(provider.set_transport("auto").is_err());
    let err = provider
        .set_model("gpt-5.6-sol")
        .expect_err("browser-only runtime must not expose API models");
    assert!(err.to_string().contains("OpenAI API credentials"));
}

#[test]
fn test_chatgpt_web_context_window_and_efforts_follow_the_catalog_level() {
    let _guard = jcode_base::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    // A catalog snapshot in the shape `jcode browser chatgpt-login` stores.
    // Write it before JCODE_HOME points here: the browser catalog memoizes per
    // path, so a lookup in that window would pin an empty snapshot.
    let option = |value: &str, label: &str, upstream: &str, ctx: usize| serde_json::json!({"value":value,"label":label,"available":true,"upstream":upstream,"context_tokens":ctx});
    let snapshot = serde_json::json!({
        "version": 1,
        "observed_at": 1,
        "models": [{"model":"gpt-6[web]","label":"GPT-6","available":true,"detail":"","expected_upstream_models":[],"slug":"gpt-6-thinking","context_tokens":262144}],
        "reasoning": {"gpt-6[web]": [
            option("none","Instant","gpt-6-instant",52815),
            option("low","Light","gpt-6-thinking:min",262144),
            option("medium","Medium","gpt-6-thinking:standard",262144),
            option("high","High","gpt-6-thinking:extended",262144),
            option("xhigh","Extra High","gpt-6-thinking:max",262144),
            option("max","Pro","gpt-6-pro:standard",410000)
        ]}
    });
    std::fs::write(
        home.path().join("chatgpt_web_model_catalog_cache.json"),
        snapshot.to_string(),
    )
    .unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", home.path());

    let provider = OpenAIProvider::new_browser_only();
    provider.set_model("gpt-6[web]").unwrap();
    let efforts: Vec<_> = provider
        .available_efforts()
        .into_iter()
        .filter(|e| !e.starts_with("swarm"))
        .collect();
    assert_eq!(efforts, ["none", "low", "medium", "high", "xhigh", "max"]);
    for (effort, window) in [
        ("none", 52815),
        ("low", 262144),
        ("xhigh", 262144),
        ("max", 410000),
    ] {
        provider.set_reasoning_effort(effort).unwrap();
        assert_eq!(provider.context_window(), window, "effort {effort}");
    }
}

#[test]
fn test_chatgpt_web_model_environment_override_is_trimmed() {
    let _guard = jcode_base::storage::lock_test_env();
    let _model = EnvVarGuard::set("JCODE_OPENAI_MODEL", "  gpt-5.6-pro[web]  ");
    let provider = OpenAIProvider::new(CodexCredentials {
        access_token: "test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    });
    assert_eq!(provider.model(), CHATGPT_WEB_MODEL);
}
