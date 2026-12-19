// Purpose: Flatten provider-incompatible alternatives, merge object intersections and prune dangling required names.
// Invariants: Preserve parent properties and descriptions, promote requirements only from allOf in root unions and remove undeclared names after merging.
// Outbound module/file tree:
// crates/jcode-schema-dialect/src/dialect/combiners.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-schema-dialect/src/dialect/combiners.rs
// └── crates/jcode-schema-dialect/src/dialect.rs
use serde_json::{Map, Value};

/// Drop `required` names the same object does not declare (#655).
pub(super) fn prune_dangling_required(out: &mut Map<String, Value>) {
    let defined: Vec<String> = out
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|properties| properties.keys().cloned())
        .collect();
    if let Some(Value::Array(required)) = out.get_mut("required") {
        required.retain(|name| {
            name.as_str()
                .is_some_and(|name| defined.iter().any(|known| known == name))
        });
        if required.is_empty() {
            out.remove("required");
        }
    }
}

/// Collapse root combiners into one object schema whose properties union every
/// branch. Runtime tool deserialization stays the authority on which
/// combination is actually valid.
pub(super) fn flatten_top_level_combiners(schema: &mut Value) {
    let Some(output) = schema.as_object_mut() else {
        return;
    };
    let mut merged_properties = output
        .get("properties")
        .and_then(Value::as_object)
        .map_or_else(Map::new, Clone::clone);
    let mut all_of_required: Vec<String> = Vec::new();
    let mut saw_combiner = false;

    for keyword in ["oneOf", "anyOf", "allOf"] {
        let Some(branches) = output.remove(keyword).and_then(|v| match v {
            Value::Array(items) => Some(items),
            _ => None,
        }) else {
            continue;
        };
        saw_combiner = true;
        for branch in branches {
            let Some(branch) = branch.as_object() else {
                continue;
            };
            if let Some(properties) = branch.get("properties").and_then(Value::as_object) {
                for (name, property) in properties {
                    merged_properties
                        .entry(name.clone())
                        .or_insert_with(|| property.clone());
                }
            }
            // Only `allOf` branches all apply, so only their `required` is safe
            // to promote; promoting an `anyOf` branch's would demand fields the
            // caller may legitimately omit.
            if keyword == "allOf"
                && let Some(required) = branch.get("required").and_then(Value::as_array)
            {
                for name in required.iter().filter_map(Value::as_str) {
                    if !all_of_required.iter().any(|e| e == name) {
                        all_of_required.push(name.to_string());
                    }
                }
            }
        }
    }

    if !saw_combiner {
        return;
    }

    output.insert("type".into(), Value::String("object".into()));
    output.insert("properties".into(), Value::Object(merged_properties));
    if !all_of_required.is_empty() {
        let required = output
            .entry("required".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(required) = required {
            for name in all_of_required {
                if !required.iter().any(|e| e.as_str() == Some(&name)) {
                    required.push(Value::String(name));
                }
            }
        }
    }
    // The union object may now require a name only one branch declared.
    if let Value::Object(map) = schema {
        prune_dangling_required(map);
    }
}

/// Combine two declarations of the same property name, keeping every key
/// either side declares. Neither is strictly more authoritative: the branch
/// narrows the type, the parent carries the description, and a tool needs both.
fn merge_property(parent: &Value, branch: &Value) -> Value {
    let (Some(parent_map), Some(branch_map)) = (parent.as_object(), branch.as_object()) else {
        return parent.clone();
    };
    let mut merged = branch_map.clone();
    for (key, value) in parent_map {
        merged.entry(key.clone()).or_insert_with(|| value.clone());
    }
    Value::Object(merged)
}

/// Collapse every combiner, at any depth, into the schema that contains it.
///
/// The branch is chosen (first, since branches are ordered by primacy) but its
/// *siblings are merged*, not discarded. Merging matters most for `properties`:
/// a multi-action tool declares its shared parameters on the parent object and
/// only its discriminator constraints in the branches, so taking the branch's
/// property map alone would silently drop nearly every parameter the tool
/// accepts. That was live for the `swarm` tool on Antigravity's Claude and
/// bridge routes until the registry-wide conformance sweep caught it.
pub(super) fn flatten_all_combiners(schema: &Value) -> Value {
    match schema {
        Value::Object(map) => {
            for combiner in ["anyOf", "oneOf", "allOf"] {
                if let Some(Value::Array(branches)) = map.get(combiner)
                    && let Some(first) = branches.first()
                {
                    let mut flattened = match flatten_all_combiners(first) {
                        Value::Object(branch) => branch,
                        other => return other,
                    };
                    for (key, value) in map {
                        if key == combiner {
                            continue;
                        }
                        let sibling = flatten_all_combiners(value);
                        match (flattened.get_mut(key), &sibling) {
                            // Union the parent's declared properties with the
                            // branch's. The parent wins on a name collision:
                            // a branch usually redeclares a shared property
                            // only to narrow it (an `enum` on a discriminator)
                            // and omits the description, so preferring the
                            // branch would delete prompt-visible text.
                            (Some(Value::Object(existing)), Value::Object(incoming))
                                if key == "properties" =>
                            {
                                for (name, property) in incoming {
                                    match existing.get(name) {
                                        Some(parent) => {
                                            existing.insert(
                                                name.clone(),
                                                merge_property(parent, property),
                                            );
                                        }
                                        None => {
                                            existing.insert(name.clone(), property.clone());
                                        }
                                    }
                                }
                            }
                            (Some(_), _) => {}
                            (None, _) => {
                                flattened.insert(key.clone(), sibling);
                            }
                        }
                    }
                    // A branch may require a discriminator the merged object
                    // does not declare, which the downstream validator rejects.
                    prune_dangling_required(&mut flattened);
                    return Value::Object(flattened);
                }
            }
            Value::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), flatten_all_combiners(v)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(flatten_all_combiners).collect()),
        _ => schema.clone(),
    }
}

/// Merge each `allOf` branch into the enclosing object and drop the `allOf`.
///
/// Lossless in principle: `allOf` branches all apply at once, so their
/// properties and requirements are simply the object's. Needed by validators
/// that accept `allOf` syntactically without intersecting it, which otherwise
/// see a tool with no properties at all.
///
/// Only object-shaped branches are merged. A branch expressing something else
/// (a bare `{"minLength": 1}` on a string, say) has nothing to contribute to a
/// property map, and dropping it only widens what the model may send while the
/// tool still validates the real call.
pub(super) fn merge_all_of_branches(out: &mut Map<String, Value>) {
    let Some(Value::Array(branches)) = out.remove("allOf") else {
        return;
    };

    // Only object-valued property declarations contribute to the union.
    // An absent (or structurally invalid) declaration contributes no names.
    let mut properties = match out.get("properties") {
        Some(Value::Object(properties)) => properties.clone(),
        _ => Map::new(),
    };
    let mut required: Vec<String> = out
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToString::to_string)
        .collect();

    for branch in &branches {
        let Some(branch) = branch.as_object() else {
            continue;
        };
        // Adopt the branch's `type` when the enclosing object declares none.
        // A schema whose only `type` lives in its `allOf` branches becomes
        // typeless once the `allOf` is gone, and a typeless tool schema is
        // rejected outright.
        if !out.contains_key("type")
            && let Some(branch_type) = branch.get("type")
        {
            out.insert("type".to_string(), branch_type.clone());
        }
        if let Some(branch_properties) = branch.get("properties").and_then(Value::as_object) {
            for (name, property) in branch_properties {
                // The enclosing object's own declaration wins: it is the more
                // specific one, and a branch usually only narrows.
                properties
                    .entry(name.clone())
                    .or_insert_with(|| property.clone());
            }
        }
        if let Some(branch_required) = branch.get("required").and_then(Value::as_array) {
            for name in branch_required.iter().filter_map(Value::as_str) {
                if !required.iter().any(|existing| existing == name) {
                    required.push(name.to_string());
                }
            }
        }
    }

    if !properties.is_empty() {
        out.insert("properties".to_string(), Value::Object(properties));
    }
    if required.is_empty() {
        out.remove("required");
    } else {
        out.insert(
            "required".to_string(),
            Value::Array(required.into_iter().map(Value::String).collect()),
        );
    }
    // A branch may have required a name no branch declared.
    prune_dangling_required(out);
}
