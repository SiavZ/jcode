// Purpose: Provide synthetic route catalogs and check curated fallback order and scoped context capacity.
// Invariants: Do not substitute media models or borrow an OAuth context window for API billing.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/agent_failover.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/agent_pool_priority.rs
// ├── crates/jcode-base/src/provider/tests/automatic_reset.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/tests/agent_failover.rs
// ├── crates/jcode-base/src/provider/tests/agent_pool_priority.rs
// ├── crates/jcode-base/src/provider/tests/automatic_reset.rs
// └── crates/jcode-base/src/provider/tests/fallback_failover.rs
fn agent_failover_set_default_model(model: &str) -> anyhow::Result<()> {
    crate::config::Config::set_default_model_only((!model.trim().is_empty()).then_some(model))
}

fn agent_failover_catalog(provider: &MultiProvider, routes: Vec<ModelRoute>) {
    // Loading a changed default can advance the catalog's config generation.
    let _ = crate::config::config();
    *provider.routes_memo.lock().unwrap() = Some(Arc::new(RoutesMemoEntry {
        built_at: std::time::Instant::now(),
        scope_key: provider.routes_memo_key(),
        auth_generation: pricing::auth_pricing_generation(),
        catalog_generation: catalog_generation(),
        listable_models: listable_model_names_from_routes(&routes),
        routes,
    }));
}

fn agent_failover_fixture(models: &[&str]) -> MultiProvider {
    crate::env::set_var("OPENAI_API_KEY", "sk-test-failover");
    let provider = test_multi_provider_with_openai();
    let source = test_anthropic_runtime();
    source.set_credential_mode(CredentialMode::OAuth).unwrap();
    source.set_oauth_account(Some("claude-otter")).unwrap();
    *provider.anthropic.write().unwrap() = Some(source);
    *provider.active.write().unwrap() = ActiveProvider::Claude;
    crate::auth::account_pool::AccountPool {
        members: vec!["claude:claude-otter".into(), "openai-api".into()],
        excluded: vec![],
        ..Default::default()
    }
    .save()
    .unwrap();
    agent_failover_catalog(
        &provider,
        models
            .iter()
            .map(|model| build_openai_api_key_route(model, true, ""))
            .collect(),
    );
    provider
}

fn agent_failover_target(provider: &MultiProvider, tokens: usize, reason: &str) -> Option<String> {
    // Changing the configured default bumps the config generation, which is
    // part of the memo key. Re-key the fixture catalog so the test keeps
    // measuring its own routes instead of the real built-in catalog.
    let routes = provider
        .routes_memo
        .lock()
        .unwrap()
        .as_ref()
        .map(|entry| entry.routes.clone());
    if let Some(routes) = routes {
        agent_failover_catalog(provider, routes);
    }
    provider
        .cross_provider_pool_prompt(
            ActiveProvider::Claude,
            ActiveProvider::OpenAI,
            reason.into(),
            tokens.saturating_mul(4),
            tokens,
        )
        .and_then(|prompt| prompt.target_route)
}

#[path = "automatic_reset.rs"]
mod automatic_reset;

#[test]
fn agent_failover_rejects_incident_sora_escape_after_oversized_oauth_failure() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        for models in [["gpt-6-astra", "sora-2-pro"], ["sora-2-pro", "gpt-6-astra"]] {
            let provider = agent_failover_fixture(&models);
            assert_eq!(
                agent_failover_target(
                    &provider,
                    1_376_145,
                    "Claude OAuth refresh token was previously rejected by Anthropic and cannot be refreshed"
                ),
                None,
                "no fitting agent route is safer than an unknown-window video model"
            );
            assert_eq!(
                agent_failover_target(&provider, 1_376_145, "context length exceeded"),
                None
            );
        }
    });
}

#[test]
fn agent_failover_prefers_curated_model_independent_of_catalog_order() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        for models in [
            ["sora-2-pro", "gpt-5.4", "gpt-6-astra"],
            ["gpt-6-astra", "sora-2-pro", "gpt-5.4"],
            ["gpt-5.4", "gpt-6-astra", "sora-2-pro"],
        ] {
            let provider = agent_failover_fixture(&models);
            assert_eq!(
                agent_failover_target(&provider, 128, "401 unauthorized"),
                Some("openai-api:gpt-6-astra".into())
            );
        }
    });
}

#[test]
fn agent_failover_curated_order_beats_larger_context_window() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        for models in [["gpt-5.4", "gpt-5.5"], ["gpt-5.5", "gpt-5.4"]] {
            let provider = agent_failover_fixture(&models);
            assert_eq!(
                agent_failover_target(&provider, 128, "401 unauthorized"),
                Some("openai-api:gpt-5.5".into()),
                "272K preferred model outranks a 1M less-preferred model when both fit"
            );
        }
    });
}

#[test]
fn agent_failover_api_capacity_does_not_inherit_codex_limits() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        let provider = agent_failover_fixture(&["gpt-5.4", "gpt-6.1-sol"]);
        models::persist_openai_model_catalog_for_scope(
            "openai-fox",
            &models::OpenAIModelCatalog {
                available_models: vec!["gpt-6.1-sol".into()],
                context_limits: HashMap::from([("gpt-6.1-sol".into(), 500_000)]),
                ..Default::default()
            },
        );
        assert_eq!(
            agent_failover_target(&provider, 625_657, "429 rate limit exceeded"),
            Some("openai-api:gpt-6.1-sol".into()),
            "a Codex catalog must not cap the platform API route"
        );

        let scope = models::openai_catalog_scope_for_credential(
            false,
            &jcode_env::var("OPENAI_API_KEY").unwrap(),
        );
        models::persist_openai_model_catalog_for_scope(
            &scope,
            &models::OpenAIModelCatalog {
                available_models: vec!["gpt-6.1-sol".into(), "gpt-5.4".into()],
                context_limits: HashMap::from([("gpt-6.1-sol".into(), 128_000)]),
                ..Default::default()
            },
        );
        assert_eq!(
            agent_failover_target(&provider, 625_657, "429 rate limit exceeded"),
            Some("openai-api:gpt-5.4".into()),
            "capacity advertised by this API credential remains authoritative"
        );
    });
}

#[test]
fn agent_failover_context_limits_follow_exact_saved_account() {
    with_clean_provider_test_env(|| {
        let rt = enter_test_runtime();
        let _guard = rt.enter();
        let provider = agent_failover_fixture(&[]);
        let mut pool = crate::auth::account_pool::AccountPool::load();
        for (account, limit) in [("openai-otter", 500_000), ("openai-fox", 900_000)] {
            auth::codex::upsert_account_from_tokens(
                account,
                "fresh",
                &format!("refresh-{account}"),
                None,
                None,
            )
            .unwrap();
            pool.members.push(format!("openai:{account}"));
            models::persist_openai_model_catalog_for_scope(
                account,
                &models::OpenAIModelCatalog {
                    available_models: vec!["gpt-6.1-sol".into()],
                    context_limits: HashMap::from([("gpt-6.1-sol".into(), limit)]),
                    ..Default::default()
                },
            );
        }
        pool.save().unwrap();
        agent_failover_catalog(
            &provider,
            ["openai-otter", "openai-fox"]
                .into_iter()
                .map(|account| ModelRoute {
                    api_method: format!("openai-oauth@{account}"),
                    ..build_openai_oauth_route("gpt-6.1-sol", true, "")
                })
                .collect(),
        );
        assert_eq!(
            agent_failover_target(&provider, 625_657, "429 rate limit exceeded"),
            Some("openai-oauth@openai-fox:gpt-6.1-sol".into()),
            "do not borrow a larger or smaller window from another login"
        );
        let messages = [Message::user_with_images(
            "Run the benchmark",
            vec![
                ("image/png".into(), "a".repeat(844_300)),
                ("image/png".into(), "b".repeat(908_712)),
            ],
        )];
        let tools = [ToolDefinition::new(
            "unloaded_catalog_tool",
            "x".repeat(700_000),
            serde_json::json!({"type": "object"}),
        )
        .deferred()];
        let (_, tokens) = MultiProvider::estimate_request_input(
            &messages,
            &tools,
            CompletionMode::Unified { system: "" },
        );
        assert!(tokens < 10_000, "images and unloaded schemas are not text");
        assert_eq!(
            agent_failover_target(&provider, tokens, "429 rate limit exceeded"),
            Some("openai-oauth@openai-otter:gpt-6.1-sol".into()),
            "the screenshot-shaped request must fit the preferred modern OAuth route"
        );
    });
}

#[path = "agent_pool_priority.rs"]
mod agent_pool_priority;
