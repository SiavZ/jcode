// Purpose: Check hosted aliases, route selection and account credential persistence.
// Invariants: Preserve curated IDs and keep endpoint configuration when clearing login state.
// Outbound module/file tree:
// crates/jcode-base/src/subscription_catalog/tests.rs
// ├── crates/jcode-base/src/auth/lifecycle/ranking.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// └── external: tempfile [test]
use super::*;

const EXPECTED_PLUS_MODELS: &[&str] = &[
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-haiku-5-5",
    "gpt-6.1-sol",
    "claude-sonnet-4-6",
];

#[test]
fn curated_model_aliases_resolve_to_canonical_ids() {
    assert_eq!(canonical_model_id("opus 5.5"), Some("claude-opus-5-5"));
    assert_eq!(
        canonical_model_id("Claude Opus 5.5"),
        Some("claude-opus-5-5")
    );
    assert_eq!(
        canonical_model_id("Claude Sonnet 5.5"),
        Some("claude-sonnet-5-5")
    );
    assert_eq!(canonical_model_id("sonnet 5.5"), Some("claude-sonnet-5-5"));
    assert_eq!(canonical_model_id("haiku-5-5"), Some("claude-haiku-5-5"));
    assert_eq!(
        canonical_model_id("Claude Haiku 5.5"),
        Some("claude-haiku-5-5")
    );
    assert_eq!(canonical_model_id("sol"), Some("gpt-6.1-sol"));
    assert_eq!(canonical_model_id("GPT 6.1 Sol"), Some("gpt-6.1-sol"));
    assert_eq!(canonical_model_id("unknown-model"), None);
}

#[test]
fn deployed_sonnet_id_is_preserved_for_managed_selection() {
    for selection in [
        "claude-sonnet-4-6",
        "sonnet 4.6",
        "Claude Sonnet 4.6",
        "claude-sonnet-4-6@anthropic",
        "claude-sonnet-4-6[1m]",
    ] {
        assert_eq!(canonical_model_id(selection), Some("claude-sonnet-4-6"));
        assert!(is_model_allowed_for_current_tier(selection));
    }
    let model = find_curated_model("claude-sonnet-4-6").unwrap();
    assert_eq!(model.routing_policy, UpstreamRoutingPolicy::ServerManaged);
    assert_eq!(model.min_tier, JcodeTier::Plus);
    let route = crate::provider::ModelRoute {
        catalog_metadata: Default::default(),
        model: model.id.to_string(),
        provider: JCODE_PROVIDER_DISPLAY_NAME.to_string(),
        api_method: JCODE_ROUTE_API_METHOD.to_string(),
        available: true,
        detail: routing_policy_detail(model),
        usage: None,
        cheapness: None,
    };
    let selection = jcode_provider_core::RouteSelection::from_model_route(&route);
    assert_eq!(selection.routed_model_spec(), "claude-sonnet-4-6");
    assert_eq!(
        selection.runtime_key,
        jcode_provider_core::RuntimeKey::JcodeSubscription
    );
}

#[test]
fn retired_models_and_unsupported_generations_are_not_curated() {
    for model in [
        "claude-opus-4-8",
        "opus 4.8",
        "claude-opus-5",
        "claude-fable-5",
        "gpt-5.4",
        "gpt-5.5",
        "gpt-5.6-sol",
        "gpt-6-sol",
        "gpt-6-astra",
        "gpt-6-luna",
        "gpt-6.1-sol-pro",
        "qwen3-coder-next",
        "devstral-2-123b",
        "deepseek-v3.2",
        "nova-2-lite",
        "minimax-m2.5",
        "mistral-large-3",
        "kimi-k2.5",
        "kimi-k2-thinking",
        "nemotron-nano-3-30b",
        "gpt-oss-120b",
        "gpt-oss-20b",
        "qwen3-next-80b",
        "glm-5",
        "glm-4.7-flash",
    ] {
        assert_eq!(canonical_model_id(model), None, "{model}");
        assert_eq!(
            canonical_model_id(&format!("{model}@openai")),
            None,
            "{model}"
        );
        assert!(!is_model_allowed_for_current_tier(model), "{model}");
    }
}

#[test]
fn curated_model_lookup_ignores_provider_pin_suffix() {
    assert_eq!(
        canonical_model_id("claude-opus-5-5@anthropic"),
        Some("claude-opus-5-5")
    );
    assert_eq!(
        canonical_model_id("gpt-6.1-sol@openai"),
        Some("gpt-6.1-sol")
    );
}

#[test]
fn default_model_is_newest_curated_flagship() {
    let ids: Vec<&str> = CURATED_MODELS.iter().map(|model| model.id).collect();
    let expected = crate::auth::lifecycle::ranked_flagship_for_provider("claude", &ids)
        .expect("curated catalog has a ranked Claude flagship");
    assert_eq!(default_model().id, expected);
    assert_eq!(default_model().id, "claude-opus-5-5");
}

#[test]
fn curated_catalog_has_exact_hosted_set_without_legacy_model_gates() {
    assert_eq!(
        CURATED_MODELS
            .iter()
            .filter(|model| model.min_tier == JcodeTier::Plus)
            .map(|model| model.id)
            .collect::<Vec<_>>(),
        EXPECTED_PLUS_MODELS
    );
    assert_eq!(
        CURATED_MODELS
            .iter()
            .filter(|model| model.min_tier == JcodeTier::Ultra)
            .map(|model| model.id)
            .collect::<Vec<_>>(),
        Vec::<&str>::new()
    );
    assert!(
        CURATED_MODELS
            .iter()
            .all(|model| model.min_tier != JcodeTier::Flagship)
    );
    assert_eq!(CURATED_MODELS.len(), 5);
    assert!(find_curated_model("magistral-small-1.2").is_none());
    assert!(find_curated_model("gemma-3-27b").is_none());
    assert!(find_curated_model("llama-4-maverick").is_none());
    assert!(find_curated_model("llama-4-scout").is_none());
    assert!(find_curated_model("nemotron-super-3-120b").is_none());
}

#[test]
fn tier_pricing_matches_launched_plans() {
    let expected = [
        (JcodeTier::Plus, "plus", "Plus", 10, 40.00),
        (JcodeTier::Pro, "pro", "Pro", 20, 80.00),
        (JcodeTier::Max, "max", "Max", 100, 400.00),
        (JcodeTier::Ultra, "ultra", "Ultra", 200, 800.00),
        (JcodeTier::Flagship, "flagship", "Solo", 1000, 4000.00),
    ];

    assert_eq!(JcodeTier::ALL, expected.map(|(tier, ..)| tier));
    for (tier, id, display_name, retail_price, usable_budget) in expected {
        assert_eq!(tier.as_str(), id);
        assert_eq!(tier.display_name(), display_name);
        assert_eq!(tier.retail_price_usd(), retail_price);
        assert_eq!(tier.usable_budget_usd(), usable_budget);
        assert_eq!(tier.included_inference_usd(), usable_budget);
        assert_eq!(tier.overage_api_price_multiplier(), 1.0);
    }
}

#[test]
fn tier_parse_round_trips() {
    for tier in JcodeTier::ALL {
        assert_eq!(JcodeTier::parse(tier.as_str()), Some(*tier));
    }
    assert_eq!(JcodeTier::parse("PLUS"), Some(JcodeTier::Plus));
    assert_eq!(JcodeTier::parse(" Pro "), Some(JcodeTier::Pro));
    assert_eq!(JcodeTier::parse("MAX"), Some(JcodeTier::Max));
    assert_eq!(JcodeTier::parse(" ultra "), Some(JcodeTier::Ultra));
    assert_eq!(JcodeTier::parse(" Flagship "), Some(JcodeTier::Flagship));
    assert_eq!(JcodeTier::parse(" Solo "), Some(JcodeTier::Flagship));
    assert_eq!(JcodeTier::parse("starter"), None);
}

#[test]
fn tier_gating_follows_catalog_order() {
    for (account_index, account_tier) in JcodeTier::ALL.iter().copied().enumerate() {
        for (required_index, required_tier) in JcodeTier::ALL.iter().copied().enumerate() {
            assert_eq!(
                account_tier.allows(required_tier),
                account_index >= required_index,
                "{} gating {}",
                account_tier.display_name(),
                required_tier.display_name()
            );
        }
    }
}

#[test]
fn every_hosted_model_is_available_from_the_base_subscription() {
    for model in CURATED_MODELS {
        assert_eq!(model.min_tier, JcodeTier::Plus, "{}", model.id);
    }

    for tier in JcodeTier::ALL {
        for model in EXPECTED_PLUS_MODELS {
            assert!(tier.allows(find_curated_model(model).unwrap().min_tier));
        }
    }
}

#[test]
fn hosted_catalog_access_does_not_depend_on_legacy_cached_tier() {
    let _guard = crate::storage::lock_test_env();
    crate::env::remove_var(JCODE_TIER_ENV);
    let temp = tempfile::tempdir().expect("temp home");
    crate::env::set_var("JCODE_HOME", temp.path().to_string_lossy().to_string());

    assert_eq!(cached_tier(), None);
    assert_eq!(effective_tier(), JcodeTier::Plus);
    for model in EXPECTED_PLUS_MODELS {
        assert!(is_model_allowed_for_current_tier(model));
    }
    assert!(is_model_allowed_for_current_tier("claude-opus-5-5"));

    crate::env::set_var(JCODE_TIER_ENV, "mystery");
    assert_eq!(cached_tier(), None);
    assert_eq!(effective_tier(), JcodeTier::Plus);

    for tier in [JcodeTier::Pro, JcodeTier::Max] {
        crate::env::set_var(JCODE_TIER_ENV, tier.as_str());
        assert_eq!(effective_tier(), tier);
        for model in EXPECTED_PLUS_MODELS {
            assert!(is_model_allowed_for_current_tier(model));
        }
        assert!(is_model_allowed_for_current_tier("claude-haiku-5-5"));
    }

    crate::env::set_var(JCODE_TIER_ENV, JcodeTier::Ultra.as_str());
    assert_eq!(effective_tier(), JcodeTier::Ultra);
    assert!(!is_model_allowed_for_current_tier("not-a-hosted-model"));
    store_cached_tier(Some(JcodeTier::Flagship)).expect("persist tier");
    assert_eq!(cached_tier(), Some(JcodeTier::Flagship));
    assert!(is_model_allowed_for_current_tier("claude-sonnet-5-5"));
    assert!(!is_model_allowed_for_current_tier("gpt-5.6-sol"));

    store_cached_tier(None).expect("clear tier");
    assert_eq!(cached_tier(), None);

    crate::env::remove_var("JCODE_HOME");
    crate::env::remove_var(JCODE_TIER_ENV);
}

#[test]
fn runtime_mode_flag_tracks_subscription_activation() {
    let _guard = crate::storage::lock_test_env();
    clear_runtime_env();
    assert!(!is_runtime_mode_enabled());

    apply_runtime_env();
    assert!(is_runtime_mode_enabled());

    clear_runtime_env();
    assert!(!is_runtime_mode_enabled());
}
