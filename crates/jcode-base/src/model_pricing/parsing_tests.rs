// Purpose: Check models.dev decoding, provider aliases and normalized lookup keys.
// Invariants: Reject broken documents while retaining valid entries alongside malformed prices.
// Outbound module/file tree:
// crates/jcode-base/src/model_pricing/parsing_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/model_pricing.rs
// ├── crates/jcode-base/src/model_pricing/lookup.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn parses_models_dev_shape() {
    let body = r#"{
            "deepseek": {
                "id": "deepseek",
                "models": {
                    "deepseek-v4-flash": {
                        "cost": {"input": 0.14, "output": 0.28, "cache_read": 0.0028}
                    },
                    "free-model": {"cost": {"input": 0, "output": 0}},
                    "no-cost-model": {}
                }
            },
            "anthropic": {
                "models": {
                    "claude-fable-5": {
                        "cost": {"input": 10, "output": 50, "cache_read": 1, "cache_write": 12.5}
                    }
                }
            }
        }"#;
    let cache = parse_api_response(body).expect("parsed");
    let deepseek = cache.providers.get("deepseek").expect("deepseek");
    assert_eq!(deepseek.len(), 2, "model without cost is skipped");
    let flash = deepseek.get("deepseek-v4-flash").expect("flash");
    assert!((flash.input_usd_per_mtok - 0.14).abs() < 1e-9);
    assert!((flash.output_usd_per_mtok - 0.28).abs() < 1e-9);
    assert_eq!(flash.cache_read_usd_per_mtok, Some(0.0028));
    assert_eq!(flash.cache_write_usd_per_mtok, None);

    let fable = cache
        .providers
        .get("anthropic")
        .and_then(|m| m.get("claude-fable-5"))
        .expect("fable");
    assert!((fable.input_usd_per_mtok - 10.0).abs() < 1e-9);
    assert_eq!(fable.cache_write_usd_per_mtok, Some(12.5));
}

#[test]
fn pricing_parser_skips_malformed_entries_without_losing_valid_prices() {
    let body = r#"{
            "not-a-provider": false,
            "missing-models": {},
            "null-models": {"models": null},
            "array-models": {"models": []},
            "future-provider": {"models": {
                "not-a-model": 1,
                "missing-cost": {},
                "null-cost": {"cost": null},
                "array-cost": {"cost": []},
                "missing-output": {"cost": {"input": 1}},
                "string-input": {"cost": {"input": "1", "output": 2}},
                "object-output": {"cost": {"input": 1, "output": {"usd": 2}}},
                "future-model": {"cost": {
                    "input": 1.25, "output": 2,
                    "cache_read": "unknown", "cache_write": false,
                    "future-tier": {"input": 100, "output": 200}
                }},
                "free-model": {"cost": {
                    "input": 0, "output": 0, "cache_read": 0, "cache_write": null
                }}
            }}
        }"#;
    let cache = parse_api_response(body).expect("valid prices survive malformed siblings");
    assert_eq!(cache.providers.len(), 1);
    let models = &cache.providers["future-provider"];
    assert_eq!(models.len(), 2);
    assert_eq!(
        models["future-model"],
        ModelCost {
            input_usd_per_mtok: 1.25,
            output_usd_per_mtok: 2.0,
            cache_read_usd_per_mtok: None,
            cache_write_usd_per_mtok: None,
        }
    );
    assert_eq!(models["free-model"].cache_read_usd_per_mtok, Some(0.0));
    assert_eq!(models["free-model"].cache_write_usd_per_mtok, None);
}

#[test]
fn pricing_parser_ignores_large_metadata_and_decodes_escaped_ids() {
    let metadata = "unrelated catalog documentation ".repeat(16_384);
    let body = serde_json::json!({
        "future-provider-\"quoted\"": {
            "documentation": metadata,
            "models": {
                "future-model-\\escaped": {
                    "capabilities": {"documentation": metadata},
                    "cost": {
                        "input": 1.25,
                        "output": 5,
                        "cache_read": 0.125,
                        "cache_write": 1.5,
                        "unrelated_metadata": metadata
                    }
                }
            }
        }
    })
    .to_string();
    let cache = parse_api_response(&body).expect("unknown metadata is ignored");
    assert_eq!(cache.providers.len(), 1);
    let models = &cache.providers["future-provider-\"quoted\""];
    assert_eq!(models.len(), 1);
    assert_eq!(
        models["future-model-\\escaped"],
        ModelCost {
            input_usd_per_mtok: 1.25,
            output_usd_per_mtok: 5.0,
            cache_read_usd_per_mtok: Some(0.125),
            cache_write_usd_per_mtok: Some(1.5),
        }
    );
}

#[test]
fn pricing_parser_validates_json_even_in_ignored_metadata() {
    assert!(
        parse_api_response(
            r#"{"provider":{"models":{"model":{"cost":{"input":1,"output":2}}},"ignored":[1,]}}"#
        )
        .is_err()
    );
    assert!(
        parse_api_response(
            r#"{"provider":{"models":{"model":{"cost":{"input":1,"output":2}}}}} trailing"#
        )
        .is_err()
    );
}

#[test]
fn rejects_empty_response() {
    assert!(parse_api_response("{}").is_err());
    assert!(parse_api_response("[]").is_err());
}

#[test]
fn provider_key_mapping_covers_jcode_providers() {
    assert_eq!(models_dev_provider_id("claude:api-key"), Some("anthropic"));
    assert_eq!(models_dev_provider_id("openai:api-key"), Some("openai"));
    assert_eq!(
        models_dev_provider_id("openai-compatible:deepseek"),
        Some("deepseek")
    );
    assert_eq!(
        models_dev_provider_id("openai-compatible:nvidia-nim"),
        Some("nvidia")
    );
    assert_eq!(models_dev_provider_id("bedrock"), Some("amazon-bedrock"));
    assert_eq!(models_dev_provider_id("unknown-thing"), None);
}

#[test]
fn lookup_normalizes_model_ids() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    clear_memory_cache_for_tests();

    save_test_cache(&[
        (
            "anthropic",
            "claude-opus-4-6",
            ModelCost {
                input_usd_per_mtok: 5.0,
                output_usd_per_mtok: 25.0,
                cache_read_usd_per_mtok: Some(0.5),
                cache_write_usd_per_mtok: Some(6.25),
            },
        ),
        (
            "openrouter",
            "kimi-k2",
            ModelCost {
                input_usd_per_mtok: 0.5,
                output_usd_per_mtok: 2.0,
                cache_read_usd_per_mtok: None,
                cache_write_usd_per_mtok: None,
            },
        ),
    ]);

    // [1m] suffix strips before lookup.
    let opus = lookup("claude:api-key", "claude-opus-4-6[1m]").expect("priced");
    assert!((opus.input_usd_per_mtok - 5.0).abs() < 1e-9);

    // provider/model ids fall back to the bare model name.
    let kimi = lookup("openrouter", "moonshotai/kimi-k2").expect("priced");
    assert!((kimi.output_usd_per_mtok - 2.0).abs() < 1e-9);
    let pinned = lookup("openrouter", "moonshotai/kimi-k2@Sail Research").expect("priced");
    assert!((pinned.output_usd_per_mtok - 2.0).abs() < 1e-9);

    assert!(lookup("claude:api-key", "claude-unknown").is_none());

    clear_memory_cache_for_tests();
    if let Some(prev) = prev_home {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}
