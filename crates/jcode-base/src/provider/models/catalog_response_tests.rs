// Purpose: Check service tiers and both supported reasoning schemas using future model IDs.
// Invariants: Preserve unknown tier identities and normalize effort ordering without admitting invalid values.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models/catalog_response_tests.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn openai_catalog_service_tiers_preserve_known_and_unknown() {
    let catalog = parse_openai_model_catalog(&serde_json::json!({
        "models": [
            {"slug":"sol", "service_tiers":[{"id":"priority"}, "fast", " PRIORITY "]},
            {"slug":"astra", "additional_speed_tiers":["fast"]},
            {"slug":"empty", "service_tiers":[], "additional_speed_tiers":["fast"]},
            {"slug":"missing"},
            {"slug":"null", "service_tiers":null, "additional_speed_tiers":["fast"]},
            {"slug":"wrong", "service_tiers":"priority"},
            {"slug":"invalid", "service_tiers":[{}, 7]},
            {"slug":"mixed", "service_tiers":["priority", {}]},
            {"slug":"blank", "service_tiers":[" "]},
            {"slug":"legacy-object", "additional_speed_tiers":[{"id":"fast"}]}
        ]
    }));
    for model in ["sol", "astra", "legacy-object"] {
        assert_eq!(
            catalog.service_tiers.get(model),
            Some(&vec!["priority".to_string()])
        );
    }
    assert_eq!(catalog.service_tiers.get("empty"), Some(&vec![]));
    for model in ["missing", "null", "wrong", "invalid", "mixed", "blank"] {
        assert!(!catalog.service_tiers.contains_key(model), "{model}");
    }
}

#[test]
fn openai_catalog_parses_string_and_object_reasoning_efforts() {
    let catalog = parse_openai_model_catalog(&serde_json::json!({
        "models": [
            {
                "slug": "gpt-5.6",
                "supported_reasoning_levels": [
                    { "reasoning_effort": "minimal" },
                    { "reasoning_effort": "high" },
                    { "reasoning_effort": "max" }
                ]
            },
            {
                "slug": "gpt-5.4",
                "supported_reasoning_efforts": ["none", "low", "xhigh"]
            }
        ]
    }));

    assert_eq!(
        catalog.reasoning_efforts.get("gpt-5.6"),
        Some(&vec![
            "minimal".to_string(),
            "high".to_string(),
            "max".to_string()
        ])
    );
    assert_eq!(
        catalog.reasoning_efforts.get("gpt-5.4"),
        Some(&vec![
            "none".to_string(),
            "low".to_string(),
            "xhigh".to_string()
        ])
    );
}

#[test]
fn advertised_reasoning_ladder_is_sorted_from_both_response_schemas() {
    for field in ["supported_reasoning_efforts", "supported_reasoning_levels"] {
        let mut model = serde_json::json!({"slug": "future-ordering-model"});
        model[field] = serde_json::json!([
            "max", {"reasoning_effort": "medium"}, "minimal",
            {"effort": "high"}, "medium", null, "unknown"
        ]);
        let catalog = parse_openai_model_catalog(&serde_json::json!({"models": [model]}));
        assert_eq!(
            catalog.reasoning_efforts["future-ordering-model"],
            ["minimal", "medium", "high", "max"],
            "schema {field}"
        );
    }
}
