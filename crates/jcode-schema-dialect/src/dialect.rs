// Purpose: Apply provider keyword and format rules, learned rejections, scalar union rewrites and structural transforms.
// Invariants: Rename before checking support, retain load-bearing keys and keep property names and literal values outside keyword filtering.
// Outbound module/file tree:
// crates/jcode-schema-dialect/src/dialect.rs
// ├── crates/jcode-schema-dialect/src/dialect/combiners.rs
// ├── crates/jcode-schema-dialect/src/keyword.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-schema-dialect/src/dialect.rs
// ├── crates/jcode-app-core/src/tool/mcp_tests/discovery.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/schema.rs
// ├── crates/jcode-provider-gemini-runtime/tests/mcp_schema_end_to_end.rs
// ├── crates/jcode-schema-dialect/src/conformance.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/quirks.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── crates/jcode-schema-dialect/src/tests.rs
// └── crates/jcode-schema-dialect/tests/type_unions.rs
//! Provider schema dialects, expressed as data.
//!
//! # Why this exists
//!
//! jcode advertises the *whole* tool array on every request, so one construct a
//! provider dislikes does not degrade one tool, it 400s every turn and the
//! provider becomes unusable. That has now happened at least eight times, each
//! with a different keyword and each fixed the same way: append the keyword to
//! that provider's hand-written deny-list and ship a release.
//!
//! | Issue | Provider | Construct |
//! |-------|----------|-----------|
//! | #446  | LM Studio | object schema without `properties` |
//! | #495  | OpenRouter | top-level `anyOf` |
//! | #543  | OpenAI | `format: "uri"` |
//! | #655  | Gemini | `required` naming an undeclared property |
//! | #687  | OpenAI | `uniqueItems` |
//! | #713  | OpenAI | property with no `type` |
//! | #754  | Gemini | `propertyNames` |
//!
//! A deny-list can only ever list what has already broken for somebody, so the
//! next unlisted keyword from the next MCP server is the next outage. The two
//! changes here break that cycle:
//!
//! 1. **Allow-lists, not deny-lists.** A dialect declares what its provider is
//!    known to accept. Anything else is dropped, so an unknown construct is
//!    inert by default rather than fatal by default.
//! 2. **One recursion.** Every dialect shares [`apply`], which walks schemas
//!    using [`crate::keyword`] classification. Adding provider knowledge is a
//!    data change, and a fix to the walk fixes it for all providers at once.

use crate::keyword::{KeywordRole, LOAD_BEARING_KEYWORDS, is_droppable, keyword_role};
use serde_json::{Map, Value};

mod combiners;
use combiners::{
    flatten_all_combiners, flatten_top_level_combiners, merge_all_of_branches,
    prune_dangling_required,
};

/// Structural rewrites a dialect can request. These are the transformations
/// that cannot be expressed as "keep this keyword", because they change shape
/// rather than remove a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DialectTransforms {
    /// Collapse `anyOf`/`oneOf`/`allOf` at the schema root into one object
    /// whose properties union every branch (Anthropic, OpenRouter: #495).
    pub flatten_top_level_combiners: bool,
    /// Collapse every combiner anywhere to its first branch (the Antigravity
    /// Gemini->Anthropic bridge, which rejects them at any depth).
    pub flatten_all_combiners: bool,
    /// Insert `properties: {}` into object-typed schemas that lack it, which
    /// strict validators require (LM Studio: #446).
    pub require_properties_on_objects: bool,
    /// Drop `required` entries naming a property the same object does not
    /// declare, which Gemini rejects outright (#655).
    pub prune_dangling_required: bool,
    /// Rewrite `const: X` as `enum: [X]` for dialects that model only `enum`.
    pub const_as_enum: bool,
    /// Rewrite `oneOf` as `anyOf` for dialects that model only `anyOf`.
    pub one_of_as_any_of: bool,
    /// Merge each `allOf` branch's `properties` into the enclosing object and
    /// drop the `allOf`.
    ///
    /// Distinct from [`Self::flatten_top_level_combiners`], which widens
    /// `anyOf`/`oneOf` alternatives at the root only. `allOf` branches all
    /// apply simultaneously, so merging them is lossless, and it applies at any
    /// depth. Needed by validators that accept `allOf` syntactically without
    /// intersecting it.
    pub merge_all_of_branches: bool,
    /// Encode type unions for Gemini's scalar protobuf type field.
    pub scalar_types: bool,
}

/// A provider's accepted JSON Schema subset plus the rewrites needed to reach
/// it. Construct these as `const` tables next to the provider they describe.
#[derive(Clone, Debug)]
pub struct DialectSpec {
    /// Stable id used for quirk persistence and diagnostics, e.g. `"gemini"`.
    pub id: &'static str,
    /// Keywords the provider is known to accept. Everything else is dropped.
    pub supported_keywords: &'static [&'static str],
    /// String `format` values the provider accepts. Empty means "any format".
    pub supported_string_formats: &'static [&'static str],
    /// Structural rewrites.
    pub transforms: DialectTransforms,
}

/// Keywords every dialect gets for free: the load-bearing set plus the
/// annotations no provider has ever objected to.
const UNIVERSAL_KEYWORDS: &[&str] = &["type", "properties", "items", "required", "enum", "title"];

impl DialectSpec {
    /// Whether this dialect keeps `key`.
    pub fn supports(&self, key: &str) -> bool {
        UNIVERSAL_KEYWORDS.contains(&key) || self.supported_keywords.contains(&key)
    }

    /// Whether a `format` value survives.
    pub fn supports_format(&self, format: &str) -> bool {
        self.supported_string_formats.is_empty() || self.supported_string_formats.contains(&format)
    }

    /// Check the spec is coherent. A dialect that forgets a load-bearing
    /// keyword would silently strip meaning from every tool, so this is
    /// asserted for all registered dialects by the crate's own tests rather
    /// than left to be discovered in production.
    pub fn validate(&self) -> Result<(), String> {
        for key in LOAD_BEARING_KEYWORDS {
            if !self.supports(key) {
                return Err(format!(
                    "dialect `{}` does not support load-bearing keyword `{key}`",
                    self.id
                ));
            }
        }
        for key in self.supported_keywords {
            if UNIVERSAL_KEYWORDS.contains(key) {
                return Err(format!(
                    "dialect `{}` redundantly lists universal keyword `{key}`",
                    self.id
                ));
            }
        }
        Ok(())
    }
}

/// Extra keywords to drop beyond the dialect's own allow-list, learned at
/// runtime from a real provider rejection (see [`crate::quirks`]).
#[derive(Clone, Debug, Default)]
pub struct LearnedQuirks {
    pub rejected_keywords: Vec<String>,
    pub rejected_formats: Vec<String>,
}

impl LearnedQuirks {
    pub fn is_empty(&self) -> bool {
        self.rejected_keywords.is_empty() && self.rejected_formats.is_empty()
    }
}

/// Normalize a tool-parameter schema into `spec`'s dialect.
pub fn apply(schema: &Value, spec: &DialectSpec) -> Value {
    apply_with_quirks(schema, spec, &LearnedQuirks::default())
}

/// [`apply`], additionally honoring keywords learned from live rejections.
pub fn apply_with_quirks(schema: &Value, spec: &DialectSpec, quirks: &LearnedQuirks) -> Value {
    let mut out = walk(schema, spec, quirks);

    if spec.transforms.flatten_all_combiners {
        out = flatten_all_combiners(&out);
    } else if spec.transforms.flatten_top_level_combiners {
        flatten_top_level_combiners(&mut out);
    }

    // A tool with no parameters is `{}` or a non-object in some MCP servers;
    // strict validators want an object schema (#446).
    if spec.transforms.require_properties_on_objects {
        match out.as_object_mut() {
            Some(map) if map.is_empty() => {
                map.insert("type".into(), Value::String("object".into()));
                map.insert("properties".into(), Value::Object(Map::new()));
            }
            None => {
                out = serde_json::json!({ "type": "object", "properties": {} });
            }
            _ => {}
        }
    }

    out
}

fn walk(schema: &Value, spec: &DialectSpec, quirks: &LearnedQuirks) -> Value {
    match schema {
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, value) in map {
                // Renames happen before the support check, because the dialect
                // supports the *renamed* keyword, not the source one. Checking
                // first would drop `oneOf` (and with it an entire branch set)
                // on the very dialects whose whole point is to accept it as
                // `anyOf`.
                let out_key = if key == "oneOf" && spec.transforms.one_of_as_any_of {
                    "anyOf"
                } else {
                    key.as_str()
                };
                let dropped_by_quirk = quirks.rejected_keywords.iter().any(|k| k == key);
                // Load-bearing keywords survive even a learned rejection: if a
                // provider truly rejects `type`, dropping it would produce a
                // meaningless tool, and the right answer is a real fix.
                if (!spec.supports(out_key) || dropped_by_quirk) && is_droppable(key) {
                    if key == "const" && spec.transforms.const_as_enum {
                        out.insert(
                            "enum".into(),
                            // A `const` value is data, so it moves verbatim.
                            Value::Array(vec![value.clone()]),
                        );
                    }
                    continue;
                }
                if key == "format" {
                    let ok = value
                        .as_str()
                        .map(|f| {
                            spec.supports_format(f)
                                && !quirks.rejected_formats.iter().any(|r| r == f)
                        })
                        .unwrap_or(false);
                    if !ok {
                        continue;
                    }
                    out.insert(key.clone(), value.clone());
                    continue;
                }

                let normalized = match keyword_role(key) {
                    KeywordRole::SubschemaMap => match value {
                        Value::Object(children) => Value::Object(
                            children
                                .iter()
                                .map(|(name, child)| (name.clone(), walk(child, spec, quirks)))
                                .collect(),
                        ),
                        other => other.clone(),
                    },
                    KeywordRole::SubschemaArray => match value {
                        Value::Array(items) => {
                            Value::Array(items.iter().map(|i| walk(i, spec, quirks)).collect())
                        }
                        other => walk(other, spec, quirks),
                    },
                    KeywordRole::Subschema => walk(value, spec, quirks),
                    KeywordRole::Data => value.clone(),
                };
                match out.get_mut(out_key) {
                    // `oneOf` renamed onto an existing `anyOf`: merge branches
                    // rather than clobbering one of them.
                    Some(Value::Array(existing)) => {
                        if let Value::Array(incoming) = normalized {
                            existing.extend(incoming);
                        }
                    }
                    _ => {
                        out.insert(out_key.to_string(), normalized);
                    }
                }
            }

            if spec.transforms.scalar_types {
                normalize_type_union(&mut out);
            }
            if spec.transforms.prune_dangling_required {
                prune_dangling_required(&mut out);
            }
            if spec.transforms.merge_all_of_branches {
                merge_all_of_branches(&mut out);
            }
            if spec.transforms.require_properties_on_objects && is_object_typed(&out) {
                out.entry("properties".to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|i| walk(i, spec, quirks)).collect()),
        _ => schema.clone(),
    }
}

/// The Gemini schema proto requires a scalar type, with nullability separate.
fn normalize_type_union(out: &mut Map<String, Value>) {
    let Some(Value::Array(types)) = out.get("type") else {
        return;
    };
    let nullable = types.iter().any(|t| t.as_str() == Some("null"));
    let types: Vec<Value> = types
        .iter()
        .filter(|t| t.as_str().is_some_and(|t| t != "null"))
        .cloned()
        .collect();
    out.remove("type");
    if nullable {
        out.insert("nullable".into(), Value::Bool(true));
    }
    match types.as_slice() {
        [single] => {
            out.insert("type".into(), single.clone());
        }
        [] => {}
        _ => {
            let branches = types
                .into_iter()
                .map(|ty| {
                    let mut branch = out.clone();
                    branch.insert("type".into(), ty);
                    Value::Object(branch)
                })
                .collect();
            out.clear();
            out.insert("anyOf".into(), Value::Array(branches));
        }
    }
}

fn is_object_typed(map: &Map<String, Value>) -> bool {
    match map.get("type") {
        Some(Value::String(t)) => t == "object",
        Some(Value::Array(types)) => types.iter().any(|t| t.as_str() == Some("object")),
        _ => false,
    }
}
