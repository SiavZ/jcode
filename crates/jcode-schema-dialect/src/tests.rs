// Purpose: Replay historical provider schema failures and verify that learned constraints change later normalization.
// Invariants: Isolate quirk stores per case, preserve keyword-like properties and enum data and reject repeated or destructive retries.
// Outbound module/file tree:
// crates/jcode-schema-dialect/src/tests.rs
// ├── crates/jcode-schema-dialect/src/conformance.rs
// ├── crates/jcode-schema-dialect/src/dialect.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/quirks.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── crates/jcode-schema-dialect/src/rejection.rs
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;
use serde_json::json;

/// Redirect this test thread's quirk store so parallel cases cannot see
/// each other's learned rejections.
fn isolate_quirks(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    quirks::use_test_path(dir.path().join(format!("{name}.json")));
    dir
}

/// The exact schema from #754 (`@playwright/mcp`'s `browser_drop`) must
/// survive the Gemini dialect with the offending keyword gone and the rest
/// of the tool intact.
#[test]
fn issue_754_playwright_schema_is_accepted_by_the_gemini_dialect() {
    let schema = json!({
        "type": "object",
        "properties": {
            "data": {
                "type": "object",
                "additionalProperties": { "type": "string" },
                "propertyNames": { "type": "string" },
                "description": "Data to drop, as a map of MIME type to string value"
            }
        },
        "required": ["data"]
    });
    let out = dialect::apply(&schema, &registry::GEMINI);
    assert!(!rejection::schema_contains_keyword(&out, "propertyNames"));
    assert!(!rejection::schema_contains_keyword(
        &out,
        "additionalProperties"
    ));
    assert_eq!(out["properties"]["data"]["type"], "object");
    assert_eq!(
        out["properties"]["data"]["description"],
        "Data to drop, as a map of MIME type to string value"
    );
    assert_eq!(out["required"], json!(["data"]));
}

/// #687: `uniqueItems` is stripped for OpenAI but the property itself, its
/// type, and its description survive.
#[test]
fn issue_687_unique_items_is_stripped_without_losing_the_property() {
    let schema = json!({
        "type": "object",
        "properties": {
            "ids": {
                "type": "array",
                "uniqueItems": true,
                "items": { "type": "string" },
                "description": "Channel ids"
            }
        }
    });
    let out = dialect::apply(&schema, &registry::OPENAI);
    assert!(out["properties"]["ids"].get("uniqueItems").is_none());
    assert_eq!(out["properties"]["ids"]["items"]["type"], "string");
    assert_eq!(out["properties"]["ids"]["description"], "Channel ids");
}

/// #543: an unsupported `format` goes, a supported one stays.
#[test]
fn issue_543_unsupported_format_is_stripped_but_supported_ones_survive() {
    let schema = json!({
        "type": "object",
        "properties": {
            "url": { "type": "string", "format": "uri" },
            "when": { "type": "string", "format": "date-time" }
        }
    });
    let out = dialect::apply(&schema, &registry::OPENAI);
    assert!(out["properties"]["url"].get("format").is_none());
    assert_eq!(out["properties"]["url"]["type"], "string");
    assert_eq!(out["properties"]["when"]["format"], "date-time");
}

/// #446: a bare no-argument object schema gains `properties`.
#[test]
fn issue_446_bare_object_schema_gains_properties() {
    let out = dialect::apply(&json!({ "type": "object" }), &registry::OPENROUTER);
    assert_eq!(out["properties"], json!({}));
    let empty = dialect::apply(&json!({}), &registry::OPENROUTER);
    assert_eq!(empty["type"], "object");
    assert_eq!(empty["properties"], json!({}));
}

/// #495: a top-level combiner is flattened into one object for providers
/// whose upstream rejects it.
#[test]
fn issue_495_top_level_combiner_is_flattened() {
    let schema = json!({
        "type": "object",
        "properties": { "action": { "type": "string" } },
        "anyOf": [
            { "properties": { "label": { "type": "string" } }, "required": ["label"] },
            { "properties": { "target": { "type": "string" } } }
        ]
    });
    let out = dialect::apply(&schema, &registry::OPENROUTER);
    assert!(out.get("anyOf").is_none());
    assert_eq!(out["properties"]["action"]["type"], "string");
    assert_eq!(out["properties"]["label"]["type"], "string");
    assert_eq!(out["properties"]["target"]["type"], "string");
}

/// #655: `required` naming a property this object does not declare is
/// dropped for Gemini, since Gemini 400s on it.
#[test]
fn issue_655_dangling_required_is_pruned_for_gemini() {
    let schema = json!({
        "type": "object",
        "properties": { "action": { "type": "string" } },
        "required": ["action", "label"]
    });
    let out = dialect::apply(&schema, &registry::GEMINI);
    assert_eq!(out["required"], json!(["action"]));
}

#[test]
fn gemini_prunes_required_without_properties_in_array_items() {
    // The original todo.add schema rejected every Antigravity Gemini turn.
    for properties in [None, Some(json!({}))] {
        let mut item = json!({
            "type": "object",
            "required": ["content", "status", "priority", "id", "confidence"],
            "additionalProperties": true
        });
        if let Some(properties) = properties {
            item["properties"] = properties;
        }
        let schema = json!({
            "type": "object",
            "properties": { "add": { "type": "array", "items": item } }
        });
        let errors = must_not_contain_unsupported_constructs(&schema, &registry::GEMINI);
        assert_eq!(
            errors
                .iter()
                .filter(|e| e.message.contains("`required` names"))
                .count(),
            5,
            "{errors:?}"
        );
        let out = dialect::apply(&schema, &registry::GEMINI);
        assert!(out["properties"]["add"]["items"].get("required").is_none());
        assert!(must_not_contain_unsupported_constructs(&out, &registry::GEMINI).is_empty());
        assert_eq!(dialect::apply(&out, &registry::GEMINI), out);
    }
}

/// The regression that made #754 a bug in the first place: a top-level-only
/// filter left the nested copy in place.
#[test]
fn stripping_reaches_arbitrarily_deep_nesting() {
    let schema = json!({
        "type": "object",
        "properties": {
            "a": { "type": "array", "items": {
                "type": "object", "properties": {
                    "b": { "type": "object", "propertyNames": { "type": "string" } }
                }
            }}
        }
    });
    let out = dialect::apply(&schema, &registry::GEMINI);
    assert!(!rejection::schema_contains_keyword(&out, "propertyNames"));
}

/// #713's sibling hazard: a *property* named like a keyword must not be
/// mistaken for the keyword and deleted.
#[test]
fn a_property_named_like_a_keyword_is_never_stripped() {
    let schema = json!({
        "type": "object",
        "properties": {
            "uniqueItems": { "type": "boolean", "description": "a real field" },
            "propertyNames": { "type": "string" }
        }
    });
    let openai = dialect::apply(&schema, &registry::OPENAI);
    assert_eq!(openai["properties"]["uniqueItems"]["type"], "boolean");
    let gemini = dialect::apply(&schema, &registry::GEMINI);
    assert_eq!(gemini["properties"]["propertyNames"]["type"], "string");
}

/// Enum values are data, so a value that happens to name a keyword must
/// survive verbatim.
#[test]
fn enum_values_that_look_like_keywords_survive() {
    let schema = json!({
        "type": "object",
        "properties": {
            "mode": { "type": "string", "enum": ["uniqueItems", "propertyNames"] }
        }
    });
    let out = dialect::apply(&schema, &registry::GEMINI);
    assert_eq!(
        out["properties"]["mode"]["enum"],
        json!(["uniqueItems", "propertyNames"])
    );
}

#[test]
fn recovery_learns_then_refuses_to_loop() {
    let _dir = isolate_quirks("recover");
    let message = "invalid_request_error (invalid_function_parameters): Invalid schema for function 'mcp__x__y': In context=('properties', 'ids'), 'somethingNew' is not permitted.";

    match recover_from_error(message, &registry::OPENAI) {
        RecoveryAction::RetryWithoutConstruct { description } => {
            assert!(description.contains("somethingNew"), "{description}");
        }
        other => panic!("expected a retry, got {other:?}"),
    }

    // The same rejection a second time means stripping it did not help, so
    // the caller must not retry again.
    assert!(matches!(
        recover_from_error(message, &registry::OPENAI),
        RecoveryAction::Unrecoverable { .. }
    ));
}

#[test]
fn a_learned_keyword_is_stripped_by_later_normalization() {
    let _dir = isolate_quirks("learned");
    let schema = json!({
        "type": "object",
        "properties": { "ids": { "type": "array", "vendorThing": true } }
    });
    // `vendorThing` is unknown to the dialect, so prevention already drops
    // it; use a keyword the dialect explicitly supports to prove the
    // learned layer adds power beyond the allow-list.
    assert!(rejection::schema_contains_keyword(
        &json!({ "minItems": 1 }),
        "minItems"
    ));
    let supported = json!({
        "type": "object",
        "properties": { "ids": { "type": "array", "minItems": 1 } }
    });
    assert!(rejection::schema_contains_keyword(
        &normalize(&supported, &registry::OPENAI),
        "minItems"
    ));

    assert!(quirks::record_keyword("openai", "minItems"));
    assert!(!rejection::schema_contains_keyword(
        &normalize(&supported, &registry::OPENAI),
        "minItems"
    ));
    let _ = schema;
}

#[test]
fn a_load_bearing_rejection_is_reported_not_absorbed() {
    let _dir = isolate_quirks("loadbearing");
    let action = recover_from_error(
        "GenerateContentRequest.tools[0].function_declarations[3].parameters: required fields ['label'] are not defined in the schema properties",
        &registry::GEMINI,
    );
    match action {
        RecoveryAction::Unrecoverable { hint } => assert!(hint.contains("required"), "{hint}"),
        other => panic!("required must never be silently dropped, got {other:?}"),
    }
}

#[test]
fn non_schema_errors_are_passed_through() {
    assert_eq!(
        recover_from_error("HTTP 503 upstream unavailable", &registry::OPENAI),
        RecoveryAction::NotSchemaRelated
    );
}

/// Found by the registry-wide conformance sweep, not by a user: flattening
/// a combiner used to keep only the chosen branch's `properties`, so the
/// `swarm` tool reached Antigravity's Claude route advertising 3 of its 44
/// parameters. Requests still succeeded, which is why nothing caught it.
#[test]
fn flattening_a_combiner_keeps_the_parent_properties() {
    let schema = json!({
        "type": "object",
        "properties": {
            "action": { "type": "string", "description": "what to do" },
            "target": { "type": "string", "description": "on what" },
            "limit": { "type": "integer" }
        },
        "required": ["action"],
        "anyOf": [
            {
                "properties": { "action": { "enum": ["spawn"] } },
                "required": ["action", "prompt"]
            },
            { "properties": { "action": { "enum": ["stop"] } } }
        ]
    });

    let out = dialect::apply(&schema, &registry::ANTIGRAVITY_CLAUDE);

    // Every parameter the tool actually accepts is still advertised.
    for name in ["action", "target", "limit"] {
        assert!(
            out["properties"].get(name).is_some(),
            "property `{name}` was dropped: {out}"
        );
    }
    // The branch's narrowing survives alongside the parent's description.
    assert_eq!(out["properties"]["action"]["enum"], json!(["spawn"]));
    assert_eq!(out["properties"]["action"]["description"], "what to do");
    assert_eq!(out["properties"]["target"]["description"], "on what");
    // No combiner survives for a route that rejects them at any depth.
    assert!(out.get("anyOf").is_none());
    // And the branch's `required` cannot name a property that is now absent.
    assert_eq!(out["required"], json!(["action"]));
}

/// A keyword the dialect accepts only under a different name must be
/// renamed, never dropped. Getting the order wrong deleted the entire
/// `oneOf` branch set (and with it the `batch` tool's whole call shape)
/// before it could be renamed to `anyOf`.
#[test]
fn a_renamed_keyword_survives_instead_of_being_dropped() {
    let schema = json!({
        "type": "object",
        "properties": {
            "tool_calls": {
                "type": "array",
                "items": {
                    "oneOf": [
                        { "type": "object", "properties": {
                            "tool": { "type": "string", "const": "read" }
                        }}
                    ]
                }
            }
        }
    });
    let out = dialect::apply(&schema, &registry::GEMINI);
    let items = &out["properties"]["tool_calls"]["items"];
    assert!(items.get("oneOf").is_none(), "oneOf must be renamed");
    assert_eq!(
        items["anyOf"][0]["properties"]["tool"]["enum"],
        json!(["read"]),
        "the branch and its const->enum rewrite must both survive: {out}"
    );
}

/// The same sweep's second finding: a branch that redeclares a shared
/// property to narrow it omits the description, so preferring the branch
/// wholesale deleted prompt-visible text from the tool.
#[test]
fn a_narrowing_branch_never_deletes_the_parent_description() {
    let schema = json!({
        "type": "object",
        "properties": { "label": { "type": "string", "description": "shown on the chip" } },
        "anyOf": [{ "properties": { "label": { "minLength": 1 } } }]
    });
    for spec in [&registry::ANTIGRAVITY_CLAUDE, &registry::ANTIGRAVITY_BRIDGE] {
        let out = dialect::apply(&schema, spec);
        assert_eq!(
            out["properties"]["label"]["description"], "shown on the chip",
            "dialect `{}` dropped the description",
            spec.id
        );
        assert_eq!(out["properties"]["label"]["type"], "string");
    }
}
