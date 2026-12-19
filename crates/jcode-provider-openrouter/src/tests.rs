// Purpose: Check provider aliases, model timestamp lookup, endpoint details and ranking.
// Invariants: Reject implausible dates, resolve provider-qualified IDs and order cache support ahead of speed.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/tests.rs
// ├── crates/jcode-provider-openrouter/src/cache.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn parse_model_spec_handles_provider_aliases_and_auto() {
    let (model, provider) = parse_model_spec("anthropic/claude-sonnet-4@Fireworks");
    assert_eq!(model, "anthropic/claude-sonnet-4");
    let provider = provider.expect("provider");
    assert_eq!(provider.name, "Fireworks");
    assert!(!provider.allow_fallbacks);

    let (model, provider) = parse_model_spec("anthropic/claude-sonnet-4@Fireworks!");
    assert_eq!(model, "anthropic/claude-sonnet-4");
    let provider = provider.expect("provider");
    assert_eq!(provider.name, "Fireworks");
    assert!(!provider.allow_fallbacks);

    let (model, provider) = parse_model_spec("moonshotai/kimi-k2.5@moonshot");
    assert_eq!(model, "moonshotai/kimi-k2.5");
    let provider = provider.expect("provider");
    assert_eq!(provider.name, "Moonshot AI");

    let (model, provider) = parse_model_spec("anthropic/claude-sonnet-4@auto");
    assert_eq!(model, "anthropic/claude-sonnet-4");
    assert!(provider.is_none());
}

#[test]
fn model_created_timestamp_from_index_handles_provider_aliases() {
    let timestamps = ModelTimestampIndex::from([
        ("anthropic/claude-opus-4.7".to_string(), 100),
        ("openai/gpt-5.4".to_string(), 200),
        ("moonshotai/kimi-k2.6".to_string(), 300),
    ]);

    assert_eq!(
        model_created_timestamp_from_index("claude-opus-4-7", &timestamps),
        Some(100)
    );
    assert_eq!(
        model_created_timestamp_from_index("gpt-5.4", &timestamps),
        Some(200)
    );
    assert_eq!(
        model_created_timestamp_from_index("moonshotai/kimi-k2.6", &timestamps),
        Some(300)
    );
    assert_eq!(
        model_created_timestamp_from_index("unknown-model", &timestamps),
        None
    );
}

fn make_endpoint(name: &str, throughput: f64, uptime: f64, cache: bool, cost: f64) -> EndpointInfo {
    EndpointInfo {
        provider_name: name.to_string(),
        tag: None,
        pricing: ModelPricing {
            prompt: Some(format!("{:.10}", cost)),
            completion: None,
            input_cache_read: if cache {
                Some("0.00000007".to_string())
            } else {
                None
            },
            input_cache_write: None,
        },
        context_length: None,
        max_completion_tokens: None,
        quantization: None,
        uptime_last_30m: Some(uptime),
        latency_last_30m: None,
        throughput_last_30m: Some(serde_json::json!({"p50": throughput})),
        supports_implicit_caching: Some(cache),
        status: Some(0),
    }
}

#[test]
fn rank_providers_prioritizes_cache_then_speed() {
    let endpoints = vec![
        make_endpoint("FastCache", 50.0, 99.0, true, 0.0000002),
        make_endpoint("FasterNoCache", 60.0, 99.0, false, 0.0000001),
    ];

    let ranked = rank_providers_from_endpoints(&endpoints);
    assert_eq!(ranked.first().map(|s| s.as_str()), Some("FastCache"));
}

#[test]
fn endpoint_detail_string_formats_common_fields() {
    let ep = EndpointInfo {
        provider_name: "TestProvider".to_string(),
        tag: None,
        pricing: ModelPricing {
            prompt: Some("0.00000045".to_string()),
            completion: Some("0.00000225".to_string()),
            input_cache_read: Some("0.00000007".to_string()),
            input_cache_write: None,
        },
        context_length: Some(131072),
        max_completion_tokens: Some(16384),
        quantization: Some("fp8".to_string()),
        uptime_last_30m: Some(99.2),
        latency_last_30m: None,
        throughput_last_30m: Some(serde_json::json!({"p50": 14.2})),
        supports_implicit_caching: Some(true),
        status: Some(0),
    };

    let detail = ep.detail_string();
    assert!(detail.contains("$0.45/M"));
    assert!(detail.contains("99%"));
    assert!(detail.contains("14tps"));
    assert!(detail.contains("cache"));
    assert!(detail.contains("fp8"));
}

#[test]
fn normalize_model_created_timestamp_rejects_implausible_dates() {
    assert_eq!(normalize_model_created_timestamp(Some(734_658_000)), None);
    assert_eq!(normalize_model_created_timestamp(Some(1_577_836_799)), None);
    assert_eq!(
        normalize_model_created_timestamp(Some(1_735_689_600)),
        Some(1_735_689_600)
    );
}
