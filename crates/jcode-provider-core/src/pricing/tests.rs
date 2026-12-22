// Purpose: Check published rates, fast and flex tiers, long-context aliases, token price conversion and Copilot quotas.
// Invariants: Assertions distinguish cache reads from input and output prices and require unsupported tiers to retain standard rates.
// Outbound module/file tree:
// crates/jcode-provider-core/src/pricing/tests.rs
// ├── crates/jcode-provider-core/src/pricing.rs
// └── crates/jcode-provider-core/src/route_pricing.rs
use super::*;
use crate::RouteBillingKind;

#[test]
fn opus_55_and_56_published_pricing_includes_discounted_cache_reads() {
    for model in ["claude-opus-5-6", "claude-opus-5-5", "claude-opus-5-5[1m]"] {
        let pricing = anthropic_api_pricing(model).expect("Opus pricing");
        assert_eq!(pricing.input_price_per_mtok_micros, Some(4_000_000));
        assert_eq!(pricing.output_price_per_mtok_micros, Some(20_000_000));
        assert_eq!(pricing.cache_read_price_per_mtok_micros, Some(200_000));
    }
}

#[test]
fn anthropic_api_pricing_long_context_uses_standard_rates() {
    // Anthropic includes the 1M context window at standard pricing, so the
    // `[1m]` suffix must not change the estimate.
    let estimate = anthropic_api_pricing("claude-opus-4-6[1m]").expect("priced model");
    assert_eq!(estimate.billing_kind, RouteBillingKind::Metered);
    assert_eq!(estimate.source, RouteCostSource::PublicApiPricing);
    assert_eq!(estimate.confidence, RouteCostConfidence::Exact);
    assert_eq!(estimate.input_price_per_mtok_micros, Some(5_000_000));
    assert_eq!(estimate.output_price_per_mtok_micros, Some(25_000_000));
    assert_eq!(estimate.cache_read_price_per_mtok_micros, Some(500_000));
    assert_eq!(
        anthropic_api_pricing("claude-opus-4-6"),
        anthropic_api_pricing("claude-opus-4-6[1m]")
    );
    assert_eq!(
        anthropic_api_pricing("claude-sonnet-4-6"),
        anthropic_api_pricing("claude-sonnet-4-6[1m]")
    );
}

#[test]
fn anthropic_api_pricing_matches_published_rates() {
    let fable = anthropic_api_pricing("claude-fable-5").expect("priced model");
    assert_eq!(fable.input_price_per_mtok_micros, Some(10_000_000));
    assert_eq!(fable.output_price_per_mtok_micros, Some(50_000_000));
    assert_eq!(fable.cache_read_price_per_mtok_micros, Some(1_000_000));

    let fable_51 = anthropic_api_pricing("claude-fable-5-1").expect("priced model");
    assert_eq!(fable_51.input_price_per_mtok_micros, Some(10_000_000));
    assert_eq!(fable_51.output_price_per_mtok_micros, Some(50_000_000));
    assert_eq!(fable_51.cache_read_price_per_mtok_micros, Some(250_000));

    let fable_52 = anthropic_api_pricing("claude-fable-5-2").expect("priced model");
    assert_eq!(fable_52.input_price_per_mtok_micros, Some(8_000_000));
    assert_eq!(fable_52.output_price_per_mtok_micros, Some(40_000_000));
    assert_eq!(fable_52.cache_read_price_per_mtok_micros, Some(200_000));

    let sonnet_56 = anthropic_api_pricing("claude-sonnet-5-6").expect("priced model");
    assert_eq!(sonnet_56.input_price_per_mtok_micros, Some(2_000_000));
    assert_eq!(sonnet_56.output_price_per_mtok_micros, Some(10_000_000));
    assert_eq!(sonnet_56.cache_read_price_per_mtok_micros, Some(100_000));

    let sonnet = anthropic_api_pricing("claude-sonnet-4-6").expect("priced model");
    assert_eq!(sonnet.input_price_per_mtok_micros, Some(3_000_000));
    assert_eq!(sonnet.output_price_per_mtok_micros, Some(15_000_000));
    assert_eq!(sonnet.cache_read_price_per_mtok_micros, Some(300_000));

    let haiku = anthropic_api_pricing("claude-haiku-4-5").expect("priced model");
    assert_eq!(haiku.input_price_per_mtok_micros, Some(1_000_000));
    assert_eq!(haiku.output_price_per_mtok_micros, Some(5_000_000));
    assert_eq!(haiku.cache_read_price_per_mtok_micros, Some(100_000));
}

#[test]
fn openrouter_token_pricing_parses_token_prices() {
    let estimate = openrouter_pricing_from_token_prices(
        Some("0.0000025"),
        Some("0.000015"),
        Some("0.00000025"),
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
fn anthropic_fast_mode_tier_bills_premium_rates() {
    // Opus 4.6 fast mode: $30/$150, cache read 0.1x fast input.
    let fast =
        anthropic_api_pricing_with_tier("claude-opus-4-6", Some("auto")).expect("priced model");
    assert_eq!(fast.input_price_per_mtok_micros, Some(30_000_000));
    assert_eq!(fast.output_price_per_mtok_micros, Some(150_000_000));
    assert_eq!(fast.cache_read_price_per_mtok_micros, Some(3_000_000));

    // Opus 4.8 fast mode: $10/$50. `priority` spelling also accepted.
    let opus48 =
        anthropic_api_pricing_with_tier("claude-opus-4-8", Some("priority")).expect("priced model");
    assert_eq!(opus48.input_price_per_mtok_micros, Some(10_000_000));
    assert_eq!(opus48.output_price_per_mtok_micros, Some(50_000_000));

    // standard_only (off) and models without fast pricing use standard rates.
    assert_eq!(
        anthropic_api_pricing_with_tier("claude-opus-4-6", Some("standard_only")),
        anthropic_api_pricing("claude-opus-4-6")
    );
    assert_eq!(
        anthropic_api_pricing_with_tier("claude-sonnet-4-6", Some("auto")),
        anthropic_api_pricing("claude-sonnet-4-6")
    );
}

#[test]
fn openai_service_tiers_bill_published_rates() {
    // gpt-5.4 priority: $5/$30.
    let priority = openai_api_pricing_with_tier("gpt-5.4", Some("priority")).expect("priced model");
    assert_eq!(priority.input_price_per_mtok_micros, Some(5_000_000));
    assert_eq!(priority.output_price_per_mtok_micros, Some(30_000_000));

    // gpt-5.4 flex: $1.25/$7.50.
    let flex = openai_api_pricing_with_tier("gpt-5.4", Some("flex")).expect("priced model");
    assert_eq!(flex.input_price_per_mtok_micros, Some(1_250_000));
    assert_eq!(flex.output_price_per_mtok_micros, Some(7_500_000));

    assert_eq!(
        openai_api_pricing_with_tier("gpt-5.2", Some("priority"))
            .unwrap()
            .input_price_per_mtok_micros,
        Some(3_500_000)
    );
    assert_eq!(
        openai_api_pricing_with_tier("gpt-5.4", None),
        openai_api_pricing("gpt-5.4")
    );
}

#[test]
fn astra_public_api_rates_cover_standard_flex_and_fast() {
    for (tier, input, output, cached) in [
        (None, 10_000_000, 50_000_000, 1_000_000),
        (Some("flex"), 5_000_000, 25_000_000, 500_000),
        (Some("priority"), 20_000_000, 100_000_000, 2_000_000),
        (Some("ultrafast"), 60_000_000, 300_000_000, 6_000_000),
    ] {
        let price = openai_api_pricing_with_tier("gpt-6-astra", tier).unwrap();
        assert_eq!(price.input_price_per_mtok_micros, Some(input));
        assert_eq!(price.output_price_per_mtok_micros, Some(output));
        assert_eq!(price.cache_read_price_per_mtok_micros, Some(cached));
    }
}

#[test]
fn current_astra_rates_and_snapshot_names_are_not_legacy_astra() {
    for model in [
        "gpt-6.2-astra",
        "gpt-6.3-astra",
        "openai/gpt-6.3-astra-2026-12-01[1m]",
    ] {
        for (tier, multiplier) in [(None, 1), (Some("fast"), 2), (Some("priority"), 2)] {
            let price = openai_api_pricing_with_tier(model, tier).unwrap();
            assert_eq!(
                price.input_price_per_mtok_micros,
                Some(8_000_000 * multiplier)
            );
            assert_eq!(
                price.output_price_per_mtok_micros,
                Some(40_000_000 * multiplier)
            );
            assert_eq!(
                price.cache_read_price_per_mtok_micros,
                Some(400_000 * multiplier)
            );
            assert_eq!(
                long_context_rates("openai:api-key", model, tier),
                Some((272_000, 2.0, 1.5))
            );
        }
        assert!(openai_api_pricing_with_tier(model, Some("flex")).is_none());
    }
    assert!(openai_api_pricing("gpt-6.3-astra-unpublished").is_none());
    assert!(openai_api_pricing("gpt-6.3-astra-☀️abc").is_none());
    assert_eq!(
        anthropic_api_pricing("claude-haiku-4-5-20251001"),
        anthropic_api_pricing("claude-haiku-4-5")
    );
    assert_eq!(
        anthropic_api_pricing_with_tier("claude-opus-5-5", Some("fast"))
            .unwrap()
            .cache_read_price_per_mtok_micros,
        Some(400_000)
    );
}

#[test]
fn sol_public_api_rates_cover_all_speed_tiers() {
    for model in ["gpt-6.1-sol", "gpt-6.1-sol[1m]"] {
        for (tier, input, output, cached) in [
            (None, 2_000_000, 10_000_000, 100_000),
            (Some("flex"), 1_000_000, 5_000_000, 50_000),
            (Some("priority"), 4_000_000, 20_000_000, 200_000),
            (Some("ultrafast"), 12_000_000, 60_000_000, 600_000),
        ] {
            let price = openai_api_pricing_with_tier(model, tier).unwrap();
            assert_eq!(price.input_price_per_mtok_micros, Some(input));
            assert_eq!(price.output_price_per_mtok_micros, Some(output));
            assert_eq!(price.cache_read_price_per_mtok_micros, Some(cached));
        }
    }
}

#[test]
fn copilot_zero_mode_marks_estimate_high_confidence_and_zero_reference_cost() {
    let estimate = copilot_pricing("claude-opus-4-6", true);
    assert_eq!(estimate.billing_kind, RouteBillingKind::IncludedQuota);
    assert_eq!(estimate.confidence, RouteCostConfidence::High);
    assert_eq!(estimate.estimated_reference_cost_micros, Some(0));
}
