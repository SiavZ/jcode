// Purpose: Verify strict schema eligibility and normalization for nested keywords, combiners, nullability and unsupported formats.
// Invariants: Well-typed input remains eligible and untyped branches must fall back without losing valid tool parameters.
// Outbound module/file tree:
// crates/jcode-provider-core/src/openai_schema/tests.rs
// ├── crates/jcode-provider-core/src/openai_schema.rs
// └── external: serde_json [test]
use super::{
    make_schema_nullable, openai_compatible_schema, schema_supports_strict, strict_normalize_schema,
};
use serde_json::json;

#[test]
fn strict_normalize_schema_marks_optional_properties_nullable_and_required() {
    let schema = json!({
        "type": "object",
        "properties": {
            "required_name": { "type": "string" },
            "optional_age": { "type": "integer" }
        },
        "required": ["required_name"]
    });

    let normalized = strict_normalize_schema(&schema);

    assert_eq!(
        normalized,
        json!({
            "type": "object",
            "properties": {
                "required_name": { "type": "string" },
                "optional_age": { "type": ["integer", "null"] }
            },
            "required": ["optional_age", "required_name"],
            "additionalProperties": false
        })
    );
}

#[test]
fn strict_normalize_schema_strips_unsupported_formats() {
    let schema = json!({
        "type": "object",
        "properties": {
            "url": { "type": "string", "format": "uri" },
            "when": { "type": "string", "format": "date-time" },
            "format": { "type": "string" }
        },
        "required": ["url", "when", "format"]
    });

    let normalized = strict_normalize_schema(&schema);

    // Unsupported format "uri" is dropped.
    assert_eq!(normalized["properties"]["url"], json!({ "type": "string" }));
    // Supported format is preserved.
    assert_eq!(
        normalized["properties"]["when"],
        json!({ "type": "string", "format": "date-time" })
    );
    // A property literally named "format" is untouched.
    assert_eq!(
        normalized["properties"]["format"],
        json!({ "type": "string" })
    );
}

#[test]
fn strict_normalize_schema_strips_nested_unsupported_formats() {
    let schema = json!({
        "type": "object",
        "properties": {
            "links": {
                "type": "array",
                "items": { "type": "string", "format": "uri" }
            }
        },
        "required": ["links"]
    });

    let normalized = strict_normalize_schema(&schema);
    assert_eq!(
        normalized["properties"]["links"]["items"],
        json!({ "type": "string" })
    );
}

#[test]
fn strict_normalize_schema_preserves_existing_nullability() {
    let schema = json!({
        "anyOf": [
            { "type": "string" },
            { "type": "null" }
        ]
    });

    assert_eq!(
        make_schema_nullable(schema.clone()),
        json!({
            "anyOf": [
                { "type": "string" },
                { "type": "null" }
            ]
        })
    );
}

#[test]
fn strict_normalize_schema_recurses_through_nested_object_keywords() {
    let schema = json!({
        "type": "object",
        "properties": {
            "child": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" }
                }
            }
        }
    });

    let normalized = strict_normalize_schema(&schema);

    assert_eq!(
        normalized,
        json!({
            "type": "object",
            "properties": {
                "child": {
                    "type": ["object", "null"],
                    "properties": {
                        "name": { "type": ["string", "null"] }
                    },
                    "required": ["name"],
                    "additionalProperties": false
                }
            },
            "required": ["child"],
            "additionalProperties": false
        })
    );
}

#[test]
fn schema_supports_strict_rejects_open_or_empty_objects() {
    assert!(!schema_supports_strict(&json!({ "type": "object" })));
    assert!(!schema_supports_strict(&json!({
        "type": "object",
        "properties": { "x": { "type": "string" } },
        "additionalProperties": true
    })));
    assert!(schema_supports_strict(&json!({
        "type": "object",
        "properties": { "x": { "type": "string" } },
        "additionalProperties": false
    })));
}

/// Regression test for issue #713: an MCP tool property with only a
/// `description` (no type keyword) made OpenAI reject the whole tool catalog.
#[test]
fn schema_supports_strict_rejects_untyped_properties() {
    assert!(!schema_supports_strict(&json!({
        "type": "object",
        "properties": {
            "key": { "type": "string" },
            "value": { "description": "JSON type depends on the key." }
        },
        "additionalProperties": false
    })));
    assert!(!schema_supports_strict(&json!({
        "type": "object",
        "properties": { "value": true },
        "additionalProperties": false
    })));
    assert!(schema_supports_strict(&json!({
        "type": "object",
        "properties": {
            "key": { "type": "string" },
            "value": { "enum": ["a", "b"] }
        },
        "additionalProperties": false
    })));
}

#[test]
fn openai_compatible_schema_flattens_allof_object_branches() {
    let schema = json!({
        "description": "Read params",
        "allOf": [
            {
                "type": "object",
                "properties": {
                    "file_path": { "type": "string" }
                },
                "required": ["file_path"]
            },
            {
                "type": "object",
                "properties": {
                    "start_line": { "type": "integer" }
                }
            }
        ]
    });

    let normalized = openai_compatible_schema(&schema);
    assert!(normalized.get("allOf").is_none());
    assert_eq!(normalized["type"], json!("object"));
    assert_eq!(normalized["description"], json!("Read params"));
    assert_eq!(
        normalized["properties"]["file_path"]["type"],
        json!("string")
    );
    assert_eq!(
        normalized["properties"]["start_line"]["type"],
        json!("integer")
    );
    assert_eq!(normalized["required"], json!(["file_path"]));
}

/// Regression test for issue #687: a valid MCP schema using `uniqueItems`
/// made OpenAI reject the whole tool catalog, blocking every turn.
#[test]
fn openai_compatible_schema_strips_unsupported_keywords() {
    let schema = json!({
        "type": "object",
        "properties": {
            "ids": {
                "type": "array",
                "items": { "type": "string" },
                "minItems": 1,
                "maxItems": 50,
                "uniqueItems": true
            },
            "fields": { "type": ["string", "null"] }
        },
        "required": ["ids"],
        "minProperties": 1
    });

    let normalized = openai_compatible_schema(&schema);

    assert!(normalized["properties"]["ids"].get("uniqueItems").is_none());
    assert!(normalized.get("minProperties").is_none());
    // Supported array constraints survive.
    assert_eq!(normalized["properties"]["ids"]["minItems"], json!(1));
    assert_eq!(normalized["properties"]["ids"]["maxItems"], json!(50));
    assert_eq!(
        normalized["properties"]["ids"]["items"]["type"],
        json!("string")
    );
    assert_eq!(normalized["required"], json!(["ids"]));

    // Strict normalization keeps it clean too.
    let strict = strict_normalize_schema(&normalized);
    assert!(strict["properties"]["ids"].get("uniqueItems").is_none());
}

/// Stripping is keyword-aware: a *property* named like an unsupported
/// keyword must be preserved.
#[test]
fn openai_compatible_schema_keeps_properties_named_like_keywords() {
    let schema = json!({
        "type": "object",
        "properties": {
            "uniqueItems": { "type": "boolean" },
            "not": { "type": "string" }
        },
        "required": ["uniqueItems"]
    });

    let normalized = openai_compatible_schema(&schema);

    assert_eq!(
        normalized["properties"]["uniqueItems"]["type"],
        json!("boolean")
    );
    assert_eq!(normalized["properties"]["not"]["type"], json!("string"));
}

/// Issue #713: `cua-driver`'s `set_config.value` declares a description and
/// no type, because its type genuinely depends on the sibling `key`. That
/// is legal JSON Schema and Anthropic accepts it, but OpenAI's strict
/// validator rejects the entire tool catalog over it, so every
/// OpenAI-route agent died on its first turn.
///
/// The fix is to fail strict eligibility closed rather than to rewrite the
/// schema: the tool is still advertised with its real shape, just without
/// `strict: true`.
#[test]
fn issue_713_a_property_without_a_type_disqualifies_strict_mode() {
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "key": { "type": "string" },
            "value": { "description": "JSON type depends on the key." }
        }
    });
    assert!(
        !schema_supports_strict(&openai_compatible_schema(&schema)),
        "a typeless property must not be sent as a strict schema"
    );
}

/// The counterpart: failing closed must not become failing always, or every
/// well-formed tool silently loses strict mode and the structured-output
/// guarantees that come with it.
#[test]
fn a_fully_typed_schema_still_qualifies_for_strict_mode() {
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "where" },
            "count": { "type": "integer" },
            "mode": { "type": "string", "enum": ["fast", "slow"] },
            "nested": {
                "type": "object",
                "properties": { "inner": { "type": "boolean" } }
            },
            "either": { "anyOf": [{ "type": "string" }, { "type": "integer" }] }
        },
        "required": ["path"]
    });
    assert!(
        schema_supports_strict(&openai_compatible_schema(&schema)),
        "every property declares its shape, so strict must stay available"
    );
}

/// Issue #711, reproduced independently against master before fixing: four
/// constructs from a real MCP catalog that jcode marked `strict: true` and
/// OpenAI then rejected, failing the entire tool catalog.
///
/// Each is legal JSON Schema that Anthropic accepts, so the fix is to fail
/// strict eligibility closed rather than to rewrite the schema.
#[test]
fn issue_711_constructs_openai_rejects_do_not_claim_strict() {
    let cases: &[(&str, serde_json::Value)] = &[
        (
            // mcp__cirqul__correct_memory: a branch that only adds a
            // constraint cannot satisfy strict object requirements. Below
            // the root, normalization keeps the combiner (root combiners
            // are flattened away, which OpenAI requires).
            "constraint-only anyOf branch",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "object",
                        "properties": { "memory_id": { "type": "string" } },
                        "anyOf": [ { "required": ["memory_id"] } ]
                    }
                }
            }),
        ),
        (
            // mcp__cirqul__create_object: OpenAI wants a `type` key on a
            // branch even when an enum already pins the values.
            "enum-only anyOf branch without a type",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "kind": { "anyOf": [ { "enum": ["a", "b"] }, { "type": "string" } ] }
                }
            }),
        ),
        (
            "array with unconstrained items",
            serde_json::json!({
                "type": "object",
                "properties": { "tags": { "type": "array" } }
            }),
        ),
        (
            // `$defs` is stripped on some paths, so a surviving `$ref`
            // cannot be resolved by the validator.
            "unresolvable $ref",
            serde_json::json!({
                "type": "object",
                "properties": { "node": { "$ref": "#/$defs/missing" } }
            }),
        ),
    ];

    for (label, schema) in cases {
        assert!(
            !schema_supports_strict(&openai_compatible_schema(schema)),
            "{label} must not be sent as a strict schema"
        );
    }
}

/// Failing closed must not become failing always: every construct below is
/// well formed, and losing strict mode for them would quietly drop the
/// structured-output guarantees on every OpenAI-route tool call.
#[test]
fn well_formed_schemas_keep_strict_mode() {
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "where" },
            "tags": { "type": "array", "items": { "type": "string" } },
            "mode": { "enum": ["fast", "slow"] },
            "either": { "anyOf": [ { "type": "string" }, { "type": "integer" } ] },
            "nested": { "type": "object", "properties": { "x": { "type": "boolean" } } }
        },
        "required": ["path"]
    });
    assert!(
        schema_supports_strict(&openai_compatible_schema(&schema)),
        "a well-formed schema must keep strict mode"
    );
}
