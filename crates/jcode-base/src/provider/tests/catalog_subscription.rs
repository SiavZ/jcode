// Purpose: Check account resets, scoped catalog hydration, service tiers and managed model switching.
// Invariants: Keep login-specific cooldowns and models separate and let live results replace offline lists.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/catalog_subscription.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/subscription_policy.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Purpose: verify native catalog, subscription, and route availability behavior.
// Inbound: hermetic provider regression suite.
// Outbound: scoped caches, isolated fixture storage, and route builders.

#[test]
fn test_openai_provider_unavailability_is_scoped_per_account() {
    with_clean_provider_test_env(|| {
        crate::auth::codex::set_active_account_override(Some("work".to_string()));
        clear_all_provider_unavailability_for_account();
        record_provider_unavailable_for_account("openai", "work rate limit");
        assert!(
            provider_unavailability_detail_for_account("openai")
                .unwrap_or_default()
                .contains("work rate limit")
        );

        crate::auth::codex::set_active_account_override(Some("personal".to_string()));
        clear_all_provider_unavailability_for_account();
        assert!(provider_unavailability_detail_for_account("openai").is_none());

        crate::auth::codex::set_active_account_override(Some("work".to_string()));
        assert!(
            provider_unavailability_detail_for_account("openai")
                .unwrap_or_default()
                .contains("work rate limit")
        );

        clear_all_provider_unavailability_for_account();
        crate::auth::codex::set_active_account_override(None);
    });
}

#[test]
fn test_openai_reset_clears_only_pinned_account_cooldown() {
    let _guard = crate::storage::lock_test_env();
    let target = "reset-pinned-target";
    let other = "reset-pinned-target-other";
    crate::auth::codex::set_active_account_override(Some(target.to_string()));
    record_provider_unavailable_for_account("openai", "target quota exhausted");
    record_model_unavailable_for_account("reset-denied-model", "model access denied");

    crate::auth::codex::set_active_account_override(Some(other.to_string()));
    record_provider_unavailable_for_account("openai", "other quota exhausted");
    clear_openai_provider_unavailability_for_account_label(Some(target));
    // Idempotent retries cannot clear a different account, including a label
    // that shares the reset target's prefix.
    clear_openai_provider_unavailability_for_account_label(Some(target));
    assert!(provider_unavailability_detail_for_account("openai").is_some());
    assert_eq!(
        crate::auth::codex::active_account_label().as_deref(),
        Some(other)
    );

    crate::auth::codex::set_active_account_override(Some(target.to_string()));
    assert!(provider_unavailability_detail_for_account("openai").is_none());
    assert!(
        model_unavailability_detail_for_account("reset-denied-model")
            .unwrap_or_default()
            .contains("model access denied")
    );
    clear_model_unavailable_for_account("reset-denied-model");
    clear_openai_provider_unavailability_for_account_label(Some(other));
    crate::auth::codex::set_active_account_override(None);
}

#[test]
fn test_openai_reset_default_scope_does_not_follow_active_account() {
    let _guard = crate::storage::lock_test_env();
    crate::auth::codex::set_active_account_override(Some("default".to_string()));
    record_provider_unavailable_for_account("openai", "default quota exhausted");
    crate::auth::codex::set_active_account_override(Some("reset-active-other".to_string()));
    record_provider_unavailable_for_account("openai", "other quota exhausted");
    clear_openai_provider_unavailability_for_account_label(None);
    assert!(provider_unavailability_detail_for_account("openai").is_some());
    clear_openai_provider_unavailability_for_account_label(Some("reset-active-other"));
    crate::auth::codex::set_active_account_override(Some("default".to_string()));
    assert!(provider_unavailability_detail_for_account("openai").is_none());
    crate::auth::codex::set_active_account_override(None);
}

#[test]
fn test_openai_model_catalog_is_scoped_per_account() {
    let _guard = crate::storage::lock_test_env();
    let work_model = "scoped-work-model-123";
    let personal_model = "scoped-personal-model-456";

    crate::auth::codex::set_active_account_override(Some("work".to_string()));
    populate_account_models(vec![work_model.to_string()]);
    assert!(known_openai_model_ids().contains(&work_model.to_string()));
    assert!(!known_openai_model_ids().contains(&personal_model.to_string()));

    crate::auth::codex::set_active_account_override(Some("personal".to_string()));
    assert!(!known_openai_model_ids().contains(&work_model.to_string()));
    populate_account_models(vec![personal_model.to_string()]);
    assert!(known_openai_model_ids().contains(&personal_model.to_string()));
    assert!(!known_openai_model_ids().contains(&work_model.to_string()));

    crate::auth::codex::set_active_account_override(Some("work".to_string()));
    assert!(known_openai_model_ids().contains(&work_model.to_string()));
    assert!(!known_openai_model_ids().contains(&personal_model.to_string()));

    crate::auth::codex::set_active_account_override(None);
}

#[test]
fn test_openai_live_catalog_replaces_static_fallback_list() {
    let _guard = crate::storage::lock_test_env();
    // known_openai_model_ids() also merges the configured API key's catalog;
    // isolate from the developer's real OPENAI_API_KEY / openai.env.
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let prev_key = jcode_env::var_os("OPENAI_API_KEY");
    crate::env::set_var("JCODE_HOME", temp_home.path());
    crate::env::remove_var("OPENAI_API_KEY");
    crate::auth::codex::set_active_account_override(Some("work".to_string()));

    populate_account_models(vec!["gpt-5.4-live-only".to_string()]);
    let models = known_openai_model_ids();
    match prev_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    if let Some(value) = prev_key {
        crate::env::set_var("OPENAI_API_KEY", value);
    }

    assert_eq!(models[0], "gpt-5.4-live-only");
    assert!(!models.contains(&jcode_provider_core::CHATGPT_WEB_MODEL.to_string()));
    // Native fallback models must be replaced. Independently observed browser
    // IDs and platform-API-only Pro IDs are separate catalog sources, not
    // native OAuth fallback entries. Web availability has its own fail-closed
    // cache and route tests.
    for extra in &models[1..] {
        assert!(
            jcode_provider_core::is_chatgpt_web_model(extra)
                || jcode_provider_core::is_openai_api_only_pro_model(extra),
            "unexpected native fallback model '{extra}' in live catalog list"
        );
    }

    crate::auth::codex::set_active_account_override(None);
}

#[test]
fn test_anthropic_live_catalog_replaces_static_fallback_list() {
    with_clean_provider_test_env(|| {
        crate::env::remove_var("ANTHROPIC_API_KEY");
        crate::auth::claude::set_active_account_override(Some("work".to_string()));

        // Use a model the static classifier does not recognize so this exercises
        // the generic catalog-driven path (>=1M cached limit => synthesized [1m]
        // alias). The id must carry no parseable version, because any versioned
        // Claude id is now classified statically (>=5.0 => native 1M, which
        // deliberately gets no redundant [1m] alias).
        let scope = anthropic_catalog_scope_for_route(true);
        populate_context_limits_for_scope(
            "claude",
            &scope,
            [("claude-nebula-preview".to_string(), 1_048_576)]
                .into_iter()
                .collect(),
        );
        populate_anthropic_models_for_scope(&scope, vec!["claude-nebula-preview".to_string()]);
        let models = known_anthropic_model_ids();

        assert_eq!(
            models,
            vec![
                "claude-nebula-preview".to_string(),
                "claude-nebula-preview[1m]".to_string()
            ]
        );

        crate::auth::claude::set_active_account_override(None);
    });
}

#[test]
fn test_openai_model_catalog_hydrates_from_disk_cache() {
    with_clean_provider_test_env(|| {
        crate::auth::codex::set_active_account_override(Some("disk-openai".to_string()));
        persist_openai_model_catalog(&OpenAIModelCatalog {
            available_models: vec!["gpt-disk-only-model".to_string()],
            context_limits: [("gpt-disk-only-model".to_string(), 424_242)]
                .into_iter()
                .collect(),
            reasoning_efforts: [(
                "gpt-disk-only-model".to_string(),
                vec!["low".to_string(), "max".to_string()],
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        });

        assert_eq!(
            cached_openai_model_ids(),
            Some(vec!["gpt-disk-only-model".to_string()])
        );
        assert_eq!(
            context_limit_for_model("gpt-disk-only-model"),
            Some(424_242)
        );
        assert_eq!(
            cached_openai_reasoning_efforts()
                .and_then(|efforts| efforts.get("gpt-disk-only-model").cloned()),
            Some(vec!["low".to_string(), "max".to_string()])
        );

        crate::auth::codex::set_active_account_override(None);
    });
}

#[test]
fn test_openai_service_tiers_scoped_disk_cache() {
    with_clean_provider_test_env(|| {
        let catalog = OpenAIModelCatalog {
            available_models: vec!["sol".to_string(), "empty".to_string()],
            service_tiers: [
                ("sol".to_string(), vec!["priority".to_string()]),
                ("empty".to_string(), vec![]),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        persist_openai_model_catalog_for_scope("tiers-a", &catalog);
        persist_openai_model_catalog_for_scope(
            "tiers-b",
            &OpenAIModelCatalog {
                available_models: vec!["astra".to_string()],
                ..Default::default()
            },
        );
        assert_eq!(
            cached_openai_service_tiers_for_scope("tiers-a"),
            Some(catalog.service_tiers)
        );
        assert_eq!(
            cached_openai_service_tiers_for_scope("tiers-b"),
            Some(Default::default())
        );
        assert_eq!(cached_openai_service_tiers_for_scope("tiers-missing"), None);
        // A subsequent snapshot replaces old claims, rather than leaking them.
        persist_openai_model_catalog_for_scope(
            "tiers-a",
            &OpenAIModelCatalog {
                available_models: vec!["sol".to_string()],
                ..Default::default()
            },
        );
        assert_eq!(
            cached_openai_service_tiers_for_scope("tiers-a"),
            Some(Default::default())
        );
        let path = crate::storage::app_config_dir()
            .unwrap()
            .join("openai_model_catalog_cache.json");
        crate::storage::write_json(
            &path,
            &serde_json::json!({
                "scopes": {"legacy": {"models": ["sol"], "observed_at_unix_secs": 1}}
            }),
        )
        .unwrap();
        assert_eq!(
            cached_openai_service_tiers_for_scope("legacy"),
            Some(Default::default())
        );
    });
}

#[test]
fn test_anthropic_model_catalog_hydrates_from_disk_cache() {
    with_clean_provider_test_env(|| {
        crate::env::remove_var("ANTHROPIC_API_KEY");
        crate::auth::claude::set_active_account_override(Some("disk-claude".to_string()));
        persist_anthropic_model_catalog(&AnthropicModelCatalog {
            available_models: vec!["claude-nebula-preview".to_string()],
            context_limits: [("claude-nebula-preview".to_string(), 1_048_576)]
                .into_iter()
                .collect(),
        });

        assert_eq!(
            cached_anthropic_model_ids(),
            Some(vec![
                "claude-nebula-preview".to_string(),
                "claude-nebula-preview[1m]".to_string()
            ])
        );
        assert_eq!(
            context_limit_for_model("claude-nebula-preview"),
            Some(1_048_576)
        );

        crate::auth::claude::set_active_account_override(None);
    });
}

#[test]
fn test_same_provider_account_candidates_include_other_openai_accounts() {
    with_clean_provider_test_env(|| {
        let now_ms = chrono::Utc::now().timestamp_millis() + 60_000;
        crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
            record_id: None,
            label: "seed-a".to_string(),
            access_token: "acc-a".to_string(),
            refresh_token: "ref-a".to_string(),
            id_token: None,
            account_id: Some("acct-a".to_string()),
            expires_at: Some(now_ms),
            email: Some("a@example.com".to_string()),
        })
        .unwrap();
        crate::auth::codex::upsert_account(crate::auth::codex::OpenAiAccount {
            record_id: None,
            label: "seed-b".to_string(),
            access_token: "acc-b".to_string(),
            refresh_token: "ref-b".to_string(),
            id_token: None,
            account_id: Some("acct-b".to_string()),
            expires_at: Some(now_ms),
            email: Some("b@example.com".to_string()),
        })
        .unwrap();

        let labels: Vec<String> =
            account_failover::stored_accounts(jcode_provider_core::AccountProviderKind::OpenAi)
                .into_iter()
                .map(|(label, _)| label)
                .collect();
        let candidates = account_failover::account_rotation(
            jcode_provider_core::AccountProviderKind::OpenAi,
            Some("openai-otter"),
            &labels,
        );
        assert_eq!(candidates, vec!["openai-fox".to_string()]);
    });
}

#[path = "subscription_policy.rs"]
mod subscription_policy;

#[path = "anthropic_scopes.rs"]
mod anthropic_scopes;

/// Account switches and relogins call this. It used to clear only OpenAI
/// markers, so a Claude usage-limit marker from the old account kept the
/// precheck skipping Claude for the new one (same label after relogin).
#[test]
fn test_clear_all_provider_unavailability_also_clears_claude_marker() {
    with_clean_provider_test_env(|| {
        crate::auth::claude::set_active_account_override(Some("default".to_string()));
        record_provider_unavailable_for_account("claude", "429 usage limit reached");
        assert!(provider_unavailability_detail_for_account("claude").is_some());
        clear_all_provider_unavailability_for_account();
        let leftover = provider_unavailability_detail_for_account("claude");
        crate::auth::claude::set_active_account_override(None);
        clear_claude_provider_unavailability_for_account_label(Some("default"));
        assert!(
            leftover.is_none(),
            "stale Claude marker survived: {leftover:?}"
        );
    });
}

#[test]
fn test_jcode_provider_model_switch_does_not_require_openrouter_key() {
    with_clean_provider_test_env(|| {
        crate::env::set_var("JCODE_API_KEY", "jcode-test-subscription-key");
        crate::env::remove_var("OPENROUTER_API_KEY");
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        runtime.block_on(async {
            let provider = crate::provider::jcode::JcodeProvider::new();
            for model in ["claude-haiku-5-5", "gpt-6.1-sol", "claude-opus-5-5"] {
                provider.set_model(model).expect("managed model switch");
                assert_eq!(provider.model(), model);
                assert_eq!(
                    jcode_env::var("JCODE_OPENROUTER_TRANSPORT_STATE").as_deref(),
                    Ok("jcode-subscription")
                );
                assert_eq!(
                    jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME").as_deref(),
                    Ok("JCODE_API_KEY")
                );
            }
            assert!(jcode_env::var_os("OPENROUTER_API_KEY").is_none());
        });
        crate::env::remove_var("JCODE_API_KEY");
    });
}
