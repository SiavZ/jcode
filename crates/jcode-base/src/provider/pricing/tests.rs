// Purpose: Check usage accounting, endpoint prices, catalog precedence and billing-mode estimates.
// Invariants: Pinned endpoints use their own rates. Unknown metered prices stay absent and curated rates override conflicting catalog entries.
// Outbound module/file tree:
// crates/jcode-base/src/provider/pricing/tests.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/model_pricing.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]

use super::*;
use crate::env;
use jcode_provider_core::{RouteBillingKind, RouteCostConfidence, RouteCostSource};

#[test]
fn metered_usage_cost_prices_split_and_subset_accounting() {
    for source in ["openai:api-key", "openrouter", "openai-compatible:deepseek"] {
        assert_eq!(metered_uncached_input(source, 100, 60, 10), 30, "{source}");
    }
    assert_eq!(metered_uncached_input("bedrock", 100, 60, 0), 100);
    // Sonnet 4.5 API: $3 input, $15 output, $0.30 cache read per MTok.
    let anthropic = metered_usage_cost_usd(
        "claude:api-key",
        "claude-sonnet-4-5",
        1_000_000,
        100_000,
        1_000_000,
        0,
    )
    .unwrap();
    assert!((anthropic - (3.0 + 1.5 + 0.3)).abs() < 1e-9, "{anthropic}");
    // Unpriced routes are unknown, never $0.
    assert!(metered_usage_cost_usd("cursor", "whatever", 1, 1, 0, 0).is_none());
}

pub(super) fn with_clean_provider_test_env<T>(f: impl FnOnce() -> T) -> T {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let prev_openai_api_key = jcode_env::var_os("OPENAI_API_KEY");
    let prev_copilot_premium = jcode_env::var_os("JCODE_COPILOT_PREMIUM");
    crate::auth::claude::set_active_account_override(None);
    crate::auth::codex::set_active_account_override(None);
    env::set_var("JCODE_HOME", temp.path());
    env::remove_var("OPENAI_API_KEY");
    env::remove_var("JCODE_COPILOT_PREMIUM");

    let result = f();

    crate::auth::claude::set_active_account_override(None);
    crate::auth::codex::set_active_account_override(None);
    if let Some(prev_home) = prev_home {
        env::set_var("JCODE_HOME", prev_home);
    } else {
        env::remove_var("JCODE_HOME");
    }
    if let Some(prev_openai_api_key) = prev_openai_api_key {
        env::set_var("OPENAI_API_KEY", prev_openai_api_key);
    } else {
        env::remove_var("OPENAI_API_KEY");
    }
    if let Some(prev_copilot_premium) = prev_copilot_premium {
        env::set_var("JCODE_COPILOT_PREMIUM", prev_copilot_premium);
    } else {
        env::remove_var("JCODE_COPILOT_PREMIUM");
    }
    result
}

#[test]
fn anthropic_api_pricing_long_context_uses_standard_rates() {
    // Anthropic bills the 1M context window at standard per-token rates.
    let estimate = anthropic_api_pricing("claude-opus-4-6[1m]").expect("priced model");
    assert_eq!(estimate.billing_kind, RouteBillingKind::Metered);
    assert_eq!(estimate.source, RouteCostSource::PublicApiPricing);
    assert_eq!(estimate.confidence, RouteCostConfidence::Exact);
    assert_eq!(estimate.input_price_per_mtok_micros, Some(5_000_000));
    assert_eq!(estimate.output_price_per_mtok_micros, Some(25_000_000));
    assert_eq!(estimate.cache_read_price_per_mtok_micros, Some(500_000));
}

#[test]
fn openrouter_pricing_from_model_pricing_parses_token_prices() {
    let pricing = openrouter::ModelPricing {
        prompt: Some("0.0000025".to_string()),
        completion: Some("0.000015".to_string()),
        input_cache_read: Some("0.00000025".to_string()),
        input_cache_write: None,
    };
    let estimate = openrouter_pricing_from_model_pricing(
        &pricing,
        RouteCostSource::OpenRouterCatalog,
        RouteCostConfidence::Medium,
        Some("test".to_string()),
    )
    .expect("parsed pricing");

    assert_eq!(estimate.input_price_per_mtok_micros, Some(2_500_000));
    assert_eq!(estimate.output_price_per_mtok_micros, Some(15_000_000));
    assert_eq!(estimate.cache_read_price_per_mtok_micros, Some(250_000));
}

#[test]
fn openrouter_pinned_endpoint_pricing_strips_pin_and_uses_endpoint_price() {
    // Regression for #1095: `model@Provider` pins used to miss both the
    // endpoint cache and the catalog and fall back to generic defaults.
    let _guard = crate::storage::lock_test_env();
    let prev_ns = jcode_env::var_os("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let namespace = format!("pricing-test-{}", std::process::id());
    env::set_var("JCODE_OPENROUTER_CACHE_NAMESPACE", &namespace);
    // No JCODE_HOME, as in a plain `cargo test`: the direct cache write
    // must still land in the test process's temp home.
    env::remove_var("JCODE_HOME");

    let model = "deepseek/deepseek-v4-pro-0813";
    let endpoints: Vec<openrouter::EndpointInfo> = serde_json::from_value(serde_json::json!([
        {
            "provider_name": "DeepInfra",
            "pricing": { "prompt": "0.0000003", "completion": "0.0000012" }
        },
        {
            "provider_name": "Sail Research",
            "pricing": { "prompt": "0.0000005", "completion": "0.0000015" }
        }
    ]))
    .expect("endpoints");
    openrouter::save_endpoints_disk_cache(model, &endpoints);

    let pinned = openrouter_route_pricing(&format!("{model}@Sail Research"), "auto")
        .expect("pinned endpoint priced");
    assert_eq!(pinned.source, RouteCostSource::OpenRouterEndpoint);
    assert_eq!(pinned.input_price_per_mtok_micros, Some(500_000));
    assert_eq!(pinned.output_price_per_mtok_micros, Some(1_500_000));

    let bare = openrouter_route_pricing(model, "auto").expect("auto route priced");
    assert_eq!(bare.input_price_per_mtok_micros, Some(300_000));

    let cache_file = format!("{namespace}_endpoints_deepseek__deepseek-v4-pro-0813.json");
    let written = crate::storage::jcode_dir()
        .expect("jcode dir")
        .join("cache")
        .join(&cache_file);
    let landed = written.is_file();
    let _ = std::fs::remove_file(&written);
    if let Some(prev) = prev_home {
        env::set_var("JCODE_HOME", prev);
    }
    match prev_ns {
        Some(prev) => env::set_var("JCODE_OPENROUTER_CACHE_NAMESPACE", prev),
        None => env::remove_var("JCODE_OPENROUTER_CACHE_NAMESPACE"),
    }
    assert!(landed, "endpoint cache must be written under the jcode dir");
    if let Some(home) = crate::storage::test_os_home() {
        assert!(!written.starts_with(home.join(".jcode")));
        assert!(!home.join(".jcode/cache").join(&cache_file).exists());
    }
}

#[test]
fn api_key_models_are_metered_or_unpriced_never_subscriptions() {
    with_clean_provider_test_env(|| {
        env::set_var("OPENAI_API_KEY", "test-key");
        let estimate = cheapness_for_route("gpt-4.1-mini", "OpenAI", "openai-oauth")
            .expect("cheapness estimate");
        assert_eq!(estimate.billing_kind, RouteBillingKind::Metered);
        assert_eq!(estimate.source, RouteCostSource::PublicApiPricing);
        for method in ["openai-api", "openai-oauth"] {
            assert!(cheapness_for_route("unknown-future-id", "OpenAI", method).is_none());
        }
    });
}

#[test]
fn cheapness_for_openai_route_prefers_metered_api_prices_when_available() {
    with_clean_provider_test_env(|| {
        env::set_var("OPENAI_API_KEY", "test-key");
        let estimate =
            cheapness_for_route("gpt-5.4", "OpenAI", "openai-oauth").expect("cheapness estimate");
        assert_eq!(estimate.billing_kind, RouteBillingKind::Metered);
        assert_eq!(estimate.source, RouteCostSource::PublicApiPricing);
    });
}

#[test]
fn copilot_zero_mode_marks_estimate_high_confidence_and_zero_reference_cost() {
    with_clean_provider_test_env(|| {
        env::set_var("JCODE_COPILOT_PREMIUM", "0");
        let estimate = copilot_pricing("claude-opus-4-6");
        assert_eq!(estimate.billing_kind, RouteBillingKind::IncludedQuota);
        assert_eq!(estimate.confidence, RouteCostConfidence::High);
        assert_eq!(estimate.estimated_reference_cost_micros, Some(0));
    });
}

#[test]
fn unified_resolver_prefers_static_tables_then_models_dev_catalog() {
    with_clean_provider_test_env(|| {
        crate::model_pricing::clear_memory_cache_for_tests();
        crate::model_pricing::save_test_cache(&[
            (
                "anthropic",
                "claude-sonnet-4-6",
                crate::model_pricing::ModelCost {
                    // Deliberately wrong so the test proves the curated
                    // static table wins over the catalog.
                    input_usd_per_mtok: 99.0,
                    output_usd_per_mtok: 99.0,
                    cache_read_usd_per_mtok: None,
                    cache_write_usd_per_mtok: None,
                },
            ),
            (
                "deepseek",
                "deepseek-v4-flash",
                crate::model_pricing::ModelCost {
                    input_usd_per_mtok: 0.14,
                    output_usd_per_mtok: 0.28,
                    cache_read_usd_per_mtok: Some(0.0028),
                    cache_write_usd_per_mtok: None,
                },
            ),
        ]);

        // Static table wins for curated Anthropic models.
        let sonnet = metered_pricing_for_source("claude:api-key", "claude-sonnet-4-6")
            .expect("priced model");
        assert_eq!(sonnet.source, RouteCostSource::PublicApiPricing);
        assert_eq!(sonnet.input_price_per_mtok_micros, Some(3_000_000));

        // Compatible profiles resolve through the models.dev catalog.
        let flash = metered_pricing_for_source("openai-compatible:deepseek", "deepseek-v4-flash")
            .expect("priced model");
        assert_eq!(flash.source, RouteCostSource::ModelsDevCatalog);
        assert_eq!(flash.input_price_per_mtok_micros, Some(140_000));
        assert_eq!(flash.output_price_per_mtok_micros, Some(280_000));
        assert_eq!(flash.cache_read_price_per_mtok_micros, Some(2_800));

        // Unknown models return None instead of a fabricated price.
        assert!(
            metered_pricing_for_source("openai-compatible:deepseek", "unknown-model").is_none()
        );

        crate::model_pricing::clear_memory_cache_for_tests();
    });
}
