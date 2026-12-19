// Purpose: Normalize tool parameters for the OpenAI dialect and check eligibility for strict structured output.
// Invariants: Untyped properties and unconstrained array items disable strict mode. Strict normalization makes optional fields nullable and closes objects.
// Outbound module/file tree:
// crates/jcode-provider-core/src/openai_schema.rs
// ├── crates/jcode-provider-core/src/openai_schema/tests.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/openai_schema.rs
// ├── crates/jcode-app-core/src/tool/mcp_tests/discovery.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/openai_schema/tests.rs
// ├── crates/jcode-provider-gemini-runtime/tests/every_provider_sends_clean_schemas.rs
// └── crates/jcode-provider-openai/src/request/tools.rs
use serde_json::Value;
use std::collections::HashSet;

/// Normalize a tool-parameter schema for the OpenAI function-parameters subset.
///
/// One construct OpenAI rejects fails the entire tool catalog rather than the
/// one tool, which is why this class of bug (#446, #495, #543, #687, #711, #713,
/// #754) has recurred: each fix appended a keyword to a deny-list, so the next
/// unlisted keyword from the next MCP server was the next outage.
///
/// The subset is now an allow-list in `jcode-schema-dialect`, shared with every
/// other provider, so a construct nobody has seen yet is dropped rather than
/// forwarded. Strict-mode eligibility and normalization stay here: they are
/// OpenAI-specific and have no dialect equivalent.
pub fn openai_compatible_schema(schema: &Value) -> Value {
    jcode_schema_dialect::normalize(schema, &jcode_schema_dialect::registry::OPENAI)
}

/// Whether a schema declares enough type information for OpenAI strict mode.
/// An "empty" schema like `{"description": "..."}` accepts any instance in JSON
/// Schema, but OpenAI's strict subset requires a concrete type keyword.
fn schema_has_type_info(schema: &Value) -> bool {
    match schema {
        Value::Bool(_) => false,
        Value::Object(map) => [
            "type",
            "enum",
            "const",
            "$ref",
            "anyOf",
            "oneOf",
            "allOf",
            "properties",
            "items",
        ]
        .iter()
        .any(|key| map.contains_key(*key)),
        _ => true,
    }
}

pub fn schema_supports_strict(schema: &Value) -> bool {
    fn check_map(map: &serde_json::Map<String, Value>) -> bool {
        let is_object_typed = match map.get("type") {
            Some(Value::String(t)) => t == "object",
            Some(Value::Array(types)) => types.iter().any(|v| v.as_str() == Some("object")),
            _ => false,
        };
        let has_properties = map
            .get("properties")
            .and_then(|v| v.as_object())
            .map(|props| !props.is_empty())
            .unwrap_or(false);

        if is_object_typed && !has_properties {
            return false;
        }
        if is_object_typed {
            if matches!(map.get("additionalProperties"), Some(Value::Bool(true))) {
                return false;
            }
            if matches!(map.get("additionalProperties"), Some(Value::Object(_))) {
                return false;
            }
        }
        // A declared property that says nothing about its type is legal JSON
        // Schema (an empty schema accepts anything) and Anthropic takes it, but
        // OpenAI's strict validator rejects the whole catalog over it (#713:
        // cua-driver's `set_config.value`, whose type genuinely depends on
        // `key`). Strict eligibility must fail closed here: the schema is still
        // sent, just without `strict: true`, so the tool stays usable.
        if let Some(Value::Object(properties)) = map.get("properties")
            && properties
                .values()
                .any(|property| !declares_a_type(property))
        {
            return false;
        }

        // The same rule inside a combiner. A branch that only adds a
        // constraint (`{"required": ["memory_id"]}`) or only an enum, with no
        // type of its own, cannot satisfy OpenAI's strict object requirements
        // and fails the whole catalog (#711, observed on a real MCP catalog).
        //
        // Branches are held to a stricter bar than properties: a bare `enum`
        // is enough to describe a property, but a combiner branch must name a
        // `type` (OpenAI reports "schema must have a 'type' key"), which is the
        // same rule the registry-wide sweep already enforces on jcode's own
        // tools.
        for combiner in ["anyOf", "oneOf", "allOf"] {
            if let Some(Value::Array(branches)) = map.get(combiner)
                && branches.iter().any(|branch| !branch_names_a_type(branch))
            {
                return false;
            }
        }

        // An array whose `items` are unconstrained: strict mode requires the
        // element shape to be known (#711).
        let is_array_typed = match map.get("type") {
            Some(Value::String(t)) => t == "array",
            Some(Value::Array(types)) => types.iter().any(|v| v.as_str() == Some("array")),
            _ => false,
        };
        if is_array_typed && !map.get("items").is_some_and(declares_a_type) {
            return false;
        }

        // A `$ref` that survived normalization points at a definition the
        // request does not carry (`$defs` is stripped for some paths), so the
        // strict validator cannot resolve it (#711).
        if map.contains_key("$ref") {
            return false;
        }

        // A property carrying no type information at all (e.g. only a
        // `description`) is valid JSON Schema, but strict normalization turns it
        // into an untyped `anyOf` branch that makes OpenAI reject the entire tool
        // catalog. Fall back to non-strict instead. See issue #713.
        if let Some(Value::Object(props)) = map.get("properties")
            && props.values().any(|prop| !schema_has_type_info(prop))
        {
            return false;
        }

        map.values().all(schema_supports_strict)
    }

    match schema {
        Value::Object(map) => check_map(map),
        Value::Array(items) => items.iter().all(schema_supports_strict),
        _ => true,
    }
}

/// Whether a subschema says anything about what it accepts.
///
/// `true` for a boolean schema: `true`/`false` are complete JSON Schemas whose
/// meaning is unambiguous, unlike an object that simply omits `type`.
fn declares_a_type(schema: &Value) -> bool {
    let Some(map) = schema.as_object() else {
        return schema.is_boolean();
    };
    const TYPE_BEARING_KEYWORDS: &[&str] = &[
        "type",
        "enum",
        "const",
        "anyOf",
        "oneOf",
        "allOf",
        "$ref",
        "properties",
        "items",
    ];
    TYPE_BEARING_KEYWORDS
        .iter()
        .any(|keyword| map.contains_key(*keyword))
}

/// Whether a combiner branch names a concrete `type`.
///
/// Stricter than [`declares_a_type`]: OpenAI accepts a property described only
/// by an `enum`, but rejects a *branch* that does not name a `type`, which is
/// what #711's `mcp__cirqul__create_object` hit with an enum-only `anyOf`
/// branch. A nested combiner is accepted here and validated on recursion.
fn branch_names_a_type(branch: &Value) -> bool {
    let Some(map) = branch.as_object() else {
        return branch.is_boolean();
    };
    map.contains_key("type")
        || map.contains_key("$ref")
        || ["anyOf", "oneOf", "allOf"]
            .iter()
            .any(|combiner| map.contains_key(*combiner))
}

fn schema_is_object_typed(map: &serde_json::Map<String, Value>) -> bool {
    match map.get("type") {
        Some(Value::String(t)) => t == "object",
        Some(Value::Array(types)) => types.iter().any(|v| v.as_str() == Some("object")),
        _ => false,
    }
}

fn schema_contains_null_type(schema: &Value) -> bool {
    schema
        .get("type")
        .and_then(Value::as_str)
        .map(|ty| ty == "null")
        .unwrap_or(false)
}

pub fn make_schema_nullable(schema: Value) -> Value {
    match schema {
        Value::Object(mut map) => {
            if let Some(Value::String(t)) = map.get("type").cloned() {
                if t != "null" {
                    map.insert(
                        "type".to_string(),
                        Value::Array(vec![Value::String(t), Value::String("null".to_string())]),
                    );
                }
                return Value::Object(map);
            }

            if let Some(Value::Array(mut types)) = map.get("type").cloned() {
                if !types.iter().any(|v| v.as_str() == Some("null")) {
                    types.push(Value::String("null".to_string()));
                }
                map.insert("type".to_string(), Value::Array(types));
                return Value::Object(map);
            }

            if let Some(Value::Array(mut any_of)) = map.get("anyOf").cloned() {
                if !any_of.iter().any(schema_contains_null_type) {
                    any_of.push(serde_json::json!({ "type": "null" }));
                }
                map.insert("anyOf".to_string(), Value::Array(any_of));
                return Value::Object(map);
            }

            serde_json::json!({
                "anyOf": [
                    Value::Object(map),
                    { "type": "null" }
                ]
            })
        }
        other => serde_json::json!({
            "anyOf": [
                other,
                { "type": "null" }
            ]
        }),
    }
}

fn normalize_strict_schema_keyword(key: &str, value: &Value) -> Value {
    match key {
        "properties" | "$defs" | "definitions" | "patternProperties" => match value {
            Value::Object(children) => Value::Object(
                children
                    .iter()
                    .map(|(child_key, child_value)| {
                        (child_key.clone(), strict_normalize_schema(child_value))
                    })
                    .collect(),
            ),
            _ => strict_normalize_schema(value),
        },
        "allOf" | "anyOf" | "oneOf" | "prefixItems" => match value {
            Value::Array(items) => {
                Value::Array(items.iter().map(strict_normalize_schema).collect())
            }
            _ => strict_normalize_schema(value),
        },
        _ => strict_normalize_schema(value),
    }
}

fn existing_required_keys(map: &serde_json::Map<String, Value>) -> HashSet<String> {
    map.get("required")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn normalize_required_properties(map: &mut serde_json::Map<String, Value>) {
    let Some(property_names) = map
        .get("properties")
        .and_then(Value::as_object)
        .map(|properties| {
            let mut names: Vec<String> = properties.keys().cloned().collect();
            names.sort();
            names
        })
    else {
        return;
    };

    let existing_required = existing_required_keys(map);

    if let Some(Value::Object(properties)) = map.get_mut("properties") {
        for (prop_name, prop_schema) in properties.iter_mut() {
            if !existing_required.contains(prop_name) {
                *prop_schema = make_schema_nullable(prop_schema.clone());
            }
        }
    }

    map.insert(
        "required".to_string(),
        Value::Array(property_names.into_iter().map(Value::String).collect()),
    );
}

/// String `format` values accepted by OpenAI strict structured-output schemas.
/// Unknown formats (e.g. "uri") cause the API to reject the request, so they
/// are stripped during normalization.
const OPENAI_SUPPORTED_STRING_FORMATS: &[&str] = &[
    "date-time",
    "time",
    "date",
    "duration",
    "email",
    "hostname",
    "ipv4",
    "ipv6",
    "uuid",
];

fn is_supported_string_format(value: &Value) -> bool {
    value
        .as_str()
        .map(|s| OPENAI_SUPPORTED_STRING_FORMATS.contains(&s))
        .unwrap_or(false)
}

pub fn strict_normalize_schema(schema: &Value) -> Value {
    fn normalize_map(map: &serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
        let mut out = serde_json::Map::new();
        for (key, value) in map {
            if key == "format" && !is_supported_string_format(value) {
                continue;
            }
            let normalized = normalize_strict_schema_keyword(key, value);
            out.insert(key.clone(), normalized);
        }

        let is_object_typed = schema_is_object_typed(&out);
        normalize_required_properties(&mut out);

        if is_object_typed || out.contains_key("properties") {
            out.insert("additionalProperties".to_string(), Value::Bool(false));
        }

        out
    }

    match schema {
        Value::Object(map) => Value::Object(normalize_map(map)),
        Value::Array(items) => Value::Array(items.iter().map(strict_normalize_schema).collect()),
        _ => schema.clone(),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod root_shape_tests {
    use super::openai_compatible_schema;

    /// OpenAI 400s the whole catalog for a root combiner ("schema must have
    /// type 'object' and not have 'oneOf'/'anyOf'/... at the top level"). The
    /// swarm tool's spawn/non-spawn branches hit this in production.
    #[test]
    fn root_any_of_is_flattened_for_openai() {
        let schema = serde_json::json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "action": { "type": "string", "enum": ["spawn", "list"] },
                "label": { "type": "string" }
            },
            "anyOf": [
                { "type": "object", "required": ["action", "label"],
                  "properties": { "action": { "type": "string", "enum": ["spawn"] },
                                  "label": { "type": "string" } } },
                { "type": "object", "required": ["action"],
                  "properties": { "action": { "type": "string", "enum": ["list"] } } }
            ]
        });
        let out = openai_compatible_schema(&schema);
        let root = out.as_object().unwrap();
        assert_eq!(root.get("type").and_then(|t| t.as_str()), Some("object"));
        for key in ["oneOf", "anyOf", "allOf", "enum", "const", "not"] {
            assert!(!root.contains_key(key), "root still has {key}: {out}");
        }
        assert!(root["properties"].get("label").is_some(), "{out}");
    }
}
