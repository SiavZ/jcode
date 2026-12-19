// Purpose: Check root combinators, object defaults and recursive schema conversion.
// Invariants: Keep unrelated keywords and propagate required fields while providing valid object properties.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/request/sanitize_schema_tests.rs
// ├── crates/jcode-provider-openrouter/src/request.rs
// └── external: serde_json [test]
use super::sanitize_tool_parameters_schema;
use serde_json::json;

#[test]
fn top_level_any_of_is_flattened_for_anthropic_family_upstreams() {
    // The swarm-tool shape from issue #495: top-level anyOf action
    // branches make Anthropic/Vertex/Bedrock upstreams reject the whole
    // request with HTTP 400, bricking fresh OpenRouter logins.
    let schema = json!({
        "type": "object",
        "properties": {
            "action": {"type": "string"},
        },
        "required": ["action"],
        "anyOf": [
            {
                "type": "object",
                "required": ["action", "label"],
                "properties": {
                    "action": {"type": "string", "enum": ["spawn"]},
                    "label": {"type": "string"}
                }
            },
            {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {"type": "string", "enum": ["list"]}
                }
            }
        ]
    });

    let sanitized = sanitize_tool_parameters_schema(&schema);

    for keyword in ["oneOf", "anyOf", "allOf"] {
        assert!(
            sanitized.get(keyword).is_none(),
            "top-level {keyword} must be flattened away: {sanitized}"
        );
    }
    // Branch-only properties merge in as optional fields.
    assert!(sanitized["properties"]["label"].is_object());
    // Pre-existing top-level shape is preserved.
    assert_eq!(sanitized["type"], "object");
    assert_eq!(sanitized["required"], json!(["action"]));
    // anyOf branch `required` must NOT be promoted (branches are
    // alternatives, not conjunctions).
    assert!(
        !sanitized["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "label"),
        "anyOf branch required must not become unconditional: {sanitized}"
    );
}

#[test]
fn top_level_all_of_promotes_required_fields() {
    let schema = json!({
        "type": "object",
        "properties": {"a": {"type": "string"}},
        "allOf": [
            {
                "type": "object",
                "required": ["b"],
                "properties": {"b": {"type": "string"}}
            }
        ]
    });

    let sanitized = sanitize_tool_parameters_schema(&schema);

    assert!(sanitized.get("allOf").is_none());
    assert!(sanitized["properties"]["b"].is_object());
    assert!(
        sanitized["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "b"),
        "allOf required applies unconditionally and must be promoted: {sanitized}"
    );
}

#[test]
fn bare_object_schema_gains_empty_properties() {
    // The no-argument MCP tool shape from issue #446.
    let sanitized = sanitize_tool_parameters_schema(&json!({"type": "object"}));
    assert_eq!(sanitized, json!({"type": "object", "properties": {}}));
}

#[test]
fn empty_and_non_object_schemas_become_empty_object_schema() {
    let expected = json!({"type": "object", "properties": {}});
    assert_eq!(sanitize_tool_parameters_schema(&json!({})), expected);
    assert_eq!(sanitize_tool_parameters_schema(&json!(null)), expected);
}

#[test]
fn existing_properties_and_unrelated_fields_are_preserved() {
    let schema = json!({
        "type": "object",
        "properties": {"path": {"type": "string", "description": "a path"}},
        "required": ["path"],
        "additionalProperties": false
    });
    assert_eq!(sanitize_tool_parameters_schema(&schema), schema);
}

#[test]
fn nested_object_schemas_are_sanitized_recursively() {
    let schema = json!({
        "type": "object",
        "properties": {
            "config": {"type": "object"},
            "items": {"type": "array", "items": {"type": "object"}},
            "choice": {"anyOf": [{"type": "object"}, {"type": "string"}]}
        }
    });
    let sanitized = sanitize_tool_parameters_schema(&schema);
    assert_eq!(
        sanitized["properties"]["config"],
        json!({"type": "object", "properties": {}})
    );
    assert_eq!(
        sanitized["properties"]["items"]["items"],
        json!({"type": "object", "properties": {}})
    );
    assert_eq!(
        sanitized["properties"]["choice"]["anyOf"][0],
        json!({"type": "object", "properties": {}})
    );
    assert_eq!(
        sanitized["properties"]["choice"]["anyOf"][1],
        json!({"type": "string"})
    );
}

#[test]
fn type_arrays_including_object_are_sanitized() {
    let sanitized = sanitize_tool_parameters_schema(&json!({"type": ["object", "null"]}));
    assert_eq!(sanitized["properties"], json!({}));
}
