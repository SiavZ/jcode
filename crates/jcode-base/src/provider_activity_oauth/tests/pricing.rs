// Purpose: Check equivalent API prices for cached input, cache writes, fast tiers and long context.
// Invariants: Unpriced tokens stay visible instead of counting as free.
// Outbound module/file tree:
// crates/jcode-base/src/provider_activity_oauth/tests/pricing.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// └── crates/jcode-base/src/provider_activity_oauth/tests.rs
use super::*;

#[test]
fn anthropic_totals_cache_pricing_and_unknown_models() {
    let usage = anthropic_priced_usage(
        "claude-sonnet-4-6",
        Some(1_000_000),
        Some(100_000),
        Some(400_000),
        None,
        None,
        None,
        None,
    );
    assert_eq!(usage.input, 1_400_000);
    assert_eq!(usage.cached, 400_000);
    assert!((usage.known_usd - 4.62).abs() < 1e-9);
    assert_eq!(usage.unpriced_requests, 0);
    let writes = anthropic_priced_usage(
        "claude-sonnet-4-6",
        Some(1_000_000),
        Some(100_000),
        Some(400_000),
        Some(200_000),
        None,
        None,
        None,
    );
    assert_eq!(writes.input, 1_600_000);
    assert_eq!(writes.cache_creation, 200_000);
    assert!((writes.known_usd - 4.62).abs() < 1e-9);
    assert_eq!(writes.unpriced_requests, 1);
    assert!(writes.display().contains("200,000 cache creation"));
    assert!(writes.display().contains("$4.62 est. + unknown cost"));
    let unknown = anthropic_priced_usage(
        "future-model",
        Some(10),
        Some(5),
        Some(20),
        Some(30),
        None,
        None,
        None,
    );
    assert_eq!(unknown.input, 60);
    assert_eq!(unknown.known_usd, 0.0);
    assert!(unknown.display().contains("cost unknown"));
    let partial = anthropic_priced_usage(
        "claude-sonnet-4-6",
        None,
        Some(5),
        None,
        None,
        None,
        None,
        None,
    );
    assert_eq!(partial.incomplete_requests, 1);
    assert_eq!(partial.unpriced_requests, 1);
}

#[test]
fn anthropic_cache_ttl_and_fast_tier_pricing() {
    for (tier, expected) in [
        (None, 15.875),
        (Some("auto"), 95.25),
        (Some("priority"), 95.25),
    ] {
        let usage = anthropic_priced_usage(
            "claude-opus-4-6",
            Some(1_000_000),
            Some(100_000),
            Some(500_000),
            Some(1_000_000),
            tier,
            Some(500_000),
            Some(500_000),
        );
        assert!((usage.known_usd - expected).abs() < 1e-9);
        assert_eq!(usage.unpriced_requests, 0);
        assert_eq!(usage.input, 2_500_000);
    }
    for (created, five, hour) in [
        (100, Some(99), Some(0)),
        (100, None, None),
        (100, Some(u64::MAX), Some(101)),
        (0, Some(1), Some(0)),
    ] {
        let usage = anthropic_priced_usage(
            "claude-opus-4-6",
            Some(1_000_000),
            Some(0),
            None,
            Some(created),
            None,
            five,
            hour,
        );
        assert_eq!(usage.unpriced_requests, 1);
        assert_eq!(usage.known_usd, 5.0);
    }
    for (five, hour, expected) in [(Some(1_000_000), None, 6.25), (None, Some(1_000_000), 10.0)] {
        let usage = anthropic_priced_usage(
            "claude-opus-4-6",
            Some(0),
            Some(0),
            None,
            Some(1_000_000),
            None,
            five,
            hour,
        );
        assert_eq!(usage.known_usd, expected);
        assert_eq!(usage.unpriced_requests, 0);
    }
}

#[test]
fn cached_input_discount_and_output_semantics() {
    let usage = priced_usage(
        "gpt-5.5",
        None,
        Some(1_000_000),
        Some(100_000),
        Some(400_000),
    );
    assert!((usage.known_usd - 10.9).abs() < 1e-9);
    assert_eq!(usage.input, 1_000_000);
    assert_eq!(usage.output, 100_000);
    let priority = priced_usage(
        "gpt-5.5",
        Some("priority"),
        Some(1_000_000),
        Some(0),
        Some(0),
    );
    assert!((priority.known_usd - 12.5).abs() < 1e-9);
}

#[test]
fn astra_equivalent_cost_uses_actual_context_length_and_tier() {
    let at_limit = priced_usage(
        "gpt-6-astra",
        None,
        Some(272_000),
        Some(1_000),
        Some(100_000),
    );
    assert!((at_limit.known_usd - 1.87).abs() < 1e-9);
    assert_eq!(at_limit.unpriced_requests, 0);
    let above = priced_usage(
        "gpt-6-astra[1m]",
        None,
        Some(272_001),
        Some(1_000),
        Some(100_000),
    );
    assert!((above.known_usd - 3.71502).abs() < 1e-9);
    for (tier, multiplier) in [("flex", 0.5), ("priority", 2.0)] {
        let usage = priced_usage(
            "gpt-6-astra",
            Some(tier),
            Some(272_001),
            Some(1_000),
            Some(100_000),
        );
        assert!((usage.known_usd - 3.71502 * multiplier).abs() < 1e-9);
    }
}
