// Purpose: Resolve Cloud Code endpoints and client metadata, classify generated turns and normalize schemas for the selected upstream.
// Invariants: Reject malformed endpoint overrides, honor stamped catalog scope and choose the schema dialect from the resolved model.
// Outbound module/file tree:
// crates/jcode-provider-antigravity/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-antigravity/src/catalog.rs
// ├── crates/jcode-provider-antigravity/src/endpoint_tests.rs
// ├── crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-gemini/src/stream.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-antigravity/src/lib.rs
// ├── crates/jcode-base/src/provider/antigravity.rs
// ├── crates/jcode-provider-antigravity-runtime/src/antigravity_tests.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// ├── crates/jcode-provider-antigravity-runtime/src/transport.rs
// ├── crates/jcode-provider-antigravity/src/endpoint_tests.rs
// ├── crates/jcode-provider-gemini-runtime/tests/every_provider_sends_clean_schemas.rs
// └── crates/jcode-provider-gemini-runtime/tests/mcp_schema_end_to_end.rs
#![deny(unsafe_code)]
use jcode_provider_gemini::CodeAssistGenerateResponse;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod catalog;
pub use catalog::*;

/// Default Cloud Code base endpoint used for Antigravity requests.
///
/// The official Antigravity IDE talks to `daily-cloudcode-pa.googleapis.com`,
/// not `cloudcode-pa.googleapis.com`. Google Front End routes by `Host`
/// header, and for consumer (`@gmail.com`) accounts allocated to the
/// `aicode-consumers` project, the non-`daily` host rejects otherwise-valid
/// requests with `HTTP 429 RESOURCE_EXHAUSTED`, even though the identical
/// token succeeds against `daily-cloudcode-pa.googleapis.com`. See
/// <https://github.com/1jehuang/jcode/issues/1329>.
pub const DEFAULT_ENDPOINT: &str = "https://daily-cloudcode-pa.googleapis.com";
/// Environment variable that overrides [`DEFAULT_ENDPOINT`], for accounts or
/// environments that need a different Cloud Code host.
pub const ENDPOINT_ENV: &str = "JCODE_ANTIGRAVITY_ENDPOINT";
const VERSION_ENV: &str = "JCODE_ANTIGRAVITY_VERSION";
pub const ANTIGRAVITY_VERSION: &str = "2.30.0";
// Google gates the Gemini 4 catalog (Neon, Argon, Hydrogen tiers) on the Hub
// client identity: `antigravity/<v>` gets the legacy free catalog and 404s on
// `gemini-4-neon-*`, while `antigravity/hub/<v>` gets the full paid catalog.
pub const X_GOOG_API_CLIENT: &str = "google-cloud-sdk vscode_cloudshelleditor/0.1";

/// Resolve the Cloud Code base endpoint, honoring [`ENDPOINT_ENV`] and
/// otherwise defaulting to [`DEFAULT_ENDPOINT`].
///
/// A configured override that is not a well-formed `http(s)://host` base URL
/// (no query string, no fragment, no trailing RPC path) falls back to
/// [`DEFAULT_ENDPOINT`] rather than silently producing broken RPC URLs: a
/// query-bearing base would send the `:fetchAvailableModels` /
/// `:generateContent` suffix as query text instead of path, and a scheme-less
/// host would fail request construction with an opaque `reqwest` builder
/// error. See [`is_valid_endpoint_base`].
pub fn antigravity_endpoint() -> String {
    jcode_env::var(ENDPOINT_ENV)
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
        .filter(|value| is_valid_endpoint_base(value))
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_string())
}

/// Whether `value` is a plausible `http(s)://host` Cloud Code base URL: an
/// absolute HTTP(S) URL with no query string or fragment. This is a
/// deliberately narrow, dependency-free check (not full RFC 3986 parsing)
/// meant only to catch the override mistakes that would otherwise silently
/// break RPC URL construction in [`fetch_models_api_url`] and
/// [`generate_content_api_url`].
fn is_valid_endpoint_base(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    !rest.is_empty() && !value.contains(['?', '#'])
}

/// Full URL for the `fetchAvailableModels` RPC against the resolved endpoint.
pub fn fetch_models_api_url() -> String {
    format!("{}/v1internal:fetchAvailableModels", antigravity_endpoint())
}

/// Full URL for the `generateContent` RPC against the resolved endpoint.
pub fn generate_content_api_url() -> String {
    format!("{}/v1internal:generateContent", antigravity_endpoint())
}

/// Full URL for the SSE streaming `streamGenerateContent` RPC against the
/// resolved endpoint.
pub fn stream_generate_content_api_url() -> String {
    format!(
        "{}/v1internal:streamGenerateContent?alt=sse",
        antigravity_endpoint()
    )
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct PersistedCatalog {
    pub models: Vec<CatalogModel>,
    pub fetched_at_rfc3339: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model_id: Option<String>,
    /// Cloud Code base endpoint (see [`antigravity_endpoint`]) the catalog was
    /// fetched from. `None` means the cache predates this field (written by an
    /// older jcode version) and its endpoint is unknown.
    ///
    /// A model catalog is endpoint-specific: model availability, ids, and
    /// quotas can differ between Cloud Code hosts (e.g. `cloudcode-pa` vs
    /// `daily-cloudcode-pa`). A cache written against one endpoint must not be
    /// trusted after the resolved endpoint changes (default flip, or a new
    /// `JCODE_ANTIGRAVITY_ENDPOINT` value), or a user could be offered a model
    /// id that the new endpoint doesn't actually serve. See
    /// [`catalog_matches_current_endpoint`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

/// Whether a persisted catalog was fetched from the endpoint currently
/// resolved by [`antigravity_endpoint`]. A cache with no recorded endpoint
/// (written before this field existed) is treated as matching, so existing
/// caches are not invalidated by an in-place upgrade; but once repersisted, a
/// stamped cache will be checked against future endpoint changes. Callers
/// should discard the cache and force a fresh fetch when this returns `false`.
pub fn catalog_matches_current_endpoint(catalog: &PersistedCatalog) -> bool {
    match catalog.endpoint.as_deref() {
        Some(endpoint) => endpoint == antigravity_endpoint(),
        None => true,
    }
}

pub fn metadata_platform() -> &'static str {
    // The Cloud Code backend currently rejects OS-specific string enum values
    // such as MACOS, WINDOWS, and LINUX for ClientMetadata.Platform. Use the
    // string value that is accepted across platforms instead of varying by OS.
    "PLATFORM_UNSPECIFIED"
}

pub fn antigravity_version() -> String {
    jcode_env::var(VERSION_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| ANTIGRAVITY_VERSION.to_string())
}

pub fn antigravity_user_agent() -> String {
    if cfg!(target_os = "windows") {
        format!("antigravity/hub/{} windows/amd64", antigravity_version())
    } else if cfg!(target_arch = "aarch64") {
        format!("antigravity/hub/{} darwin/arm64", antigravity_version())
    } else {
        format!("antigravity/hub/{} darwin/amd64", antigravity_version())
    }
}

pub fn client_metadata_header() -> String {
    format!(
        "{{\"ideType\":\"ANTIGRAVITY\",\"platform\":\"{}\",\"pluginType\":\"GEMINI\"}}",
        metadata_platform()
    )
}

/// Whether a resolved Antigravity model id targets an Anthropic Claude model.
pub fn model_is_claude(model: &str) -> bool {
    model.trim().to_ascii_lowercase().contains("claude")
}

/// Whether a `generateContent` response is an abnormal turn that produced no
/// usable output (no text, no function call). This is the shape Gemini-3
/// "thinking" models intermittently return when they emit Python-style
/// pseudo-code instead of a clean functionCall: `finish_reason ==
/// MALFORMED_FUNCTION_CALL` (or another non-terminal reason) with empty content.
/// Such a turn is worth one transparent retry before surfacing an error.
///
/// Normal terminal reasons (`STOP`, `MAX_TOKENS`, unspecified) are never treated
/// as retryable here, even with empty content, so a legitimately empty answer is
/// not retried in a loop.
pub fn is_retryable_empty_turn(response: &CodeAssistGenerateResponse) -> bool {
    let Some(candidate) = response
        .response
        .as_ref()
        .and_then(|r| r.candidates.as_ref())
        .and_then(|c| c.first())
    else {
        // No candidate at all is handled separately (hard error), not retried here.
        return false;
    };
    let produced_output = candidate
        .content
        .as_ref()
        .map(|content| {
            content.parts.iter().any(|part| {
                part.function_call.is_some()
                    || (!part.is_thought()
                        && part.text.as_deref().is_some_and(|text| !text.is_empty()))
            })
        })
        .unwrap_or(false);
    if produced_output {
        return false;
    }
    candidate
        .finish_reason
        .as_deref()
        .map(|reason| {
            !matches!(
                reason.to_ascii_uppercase().as_str(),
                "STOP" | "MAX_TOKENS" | "FINISH_REASON_UNSPECIFIED" | ""
            )
        })
        .unwrap_or(false)
}

/// Detect the recovery marker used when unsigned historical tool calls have to
/// be downgraded to text. Gemini can imitate that marker as a new assistant
/// response, which looks like a tool call but is not safe to execute.
pub fn is_pseudo_tool_call_turn(response: &CodeAssistGenerateResponse) -> bool {
    response
        .response
        .as_ref()
        .and_then(|response| response.candidates.as_ref())
        .and_then(|candidates| candidates.first())
        .and_then(|candidate| candidate.content.as_ref())
        .is_some_and(|content| {
            content.parts.iter().any(|part| {
                !part.is_thought()
                    && part
                        .text
                        .as_deref()
                        .is_some_and(jcode_provider_gemini::stream::is_pseudo_tool_call_text)
            })
        })
}

/// Remap model ids that the Antigravity catalog advertises but the
/// `generateContent`/`streamGenerateContent` backend cannot actually service,
/// onto an equivalent id that works.
///
/// `gemini-3.1-pro-high` is advertised as `available` and is a *recognized* id
/// (a typo'd id returns HTTP 404, but this one returns HTTP 400), yet every
/// request for it is rejected with a detail-less HTTP 400 "Request contains an
/// invalid argument" on both the unary and streaming endpoints, across all
/// client versions, with or without tools, and regardless of `generationConfig`
/// / `thinkingConfig`. The sibling `gemini-3.1-pro-low` accepts byte-identical
/// requests and succeeds, and `gemini-pro-agent` advertises the *same* display
/// name ("Gemini 3.1 Pro (High)"), provider, and token limits while accepting
/// the same requests, so it is the working route to the High Pro model. Map the
/// broken id onto it so users who pick "Gemini 3.1 Pro (High)" get a working
/// model instead of a hard 400.
pub fn remap_unsupported_model(model: &str) -> &str {
    match model {
        "gemini-3.1-pro-high" => "gemini-pro-agent",
        other => other,
    }
}

/// Whether a resolved Antigravity model id targets a Gemini model.
pub fn model_is_gemini(model: &str) -> bool {
    model.trim().to_ascii_lowercase().starts_with("gemini")
}

/// The schema dialect the Antigravity backend will validate a request against,
/// which depends on which upstream the resolved model is routed to.
///
/// The Cloud Code backend multiplexes several upstreams behind one
/// `generateContent` endpoint, and each validates tool schemas differently:
///
/// - **Gemini** (native): an OpenAPI 3.0 subset. Rejects draft keywords such as
///   `propertyNames` (#754) and `required` naming an undeclared property (#655).
/// - **Claude** (Gemini->Anthropic translation): rejects combiners
///   (`anyOf`/`oneOf`/`allOf`) at any depth with HTTP 400 "must match JSON
///   Schema draft 2020-12".
/// - **gpt-oss / other OpenAI-compatible bridges**: round-trip numeric bounds
///   through a protobuf `int64`, which proto3 JSON re-encodes as a string, then
///   reject the string ("'10' is not of type 'integer'").
pub fn antigravity_dialect(model: &str) -> &'static jcode_schema_dialect::DialectSpec {
    if model_is_gemini(model) {
        &jcode_schema_dialect::registry::GEMINI
    } else if model_is_claude(model) {
        &jcode_schema_dialect::registry::ANTIGRAVITY_CLAUDE
    } else {
        &jcode_schema_dialect::registry::ANTIGRAVITY_BRIDGE
    }
}

/// Normalize a tool-parameter JSON schema for the Antigravity backend path the
/// resolved model uses. See [`antigravity_dialect`] for the per-upstream rules
/// and `jcode-schema-dialect` for why the subsets are allow-lists.
pub fn antigravity_compatible_schema(schema: &Value, model: &str) -> Value {
    jcode_schema_dialect::normalize(schema, antigravity_dialect(model))
}

/// Numeric JSON Schema bounds an OpenAI-compatible Antigravity bridge corrupts
/// when round-tripping through a protobuf `int64` field.
const NUMERIC_SCHEMA_BOUND_KEYS: &[&str] = &[
    "minItems",
    "maxItems",
    "minLength",
    "maxLength",
    "minProperties",
    "maxProperties",
];

/// Recursively drop [`NUMERIC_SCHEMA_BOUND_KEYS`] from a schema. See
/// `antigravity_compatible_schema` for why this is needed.
pub fn strip_numeric_schema_bounds(schema: &Value) -> Value {
    match schema {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                if NUMERIC_SCHEMA_BOUND_KEYS.contains(&key.as_str()) {
                    continue;
                }
                out.insert(key.clone(), strip_numeric_schema_bounds(value));
            }
            Value::Object(out)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(strip_numeric_schema_bounds).collect())
        }
        _ => schema.clone(),
    }
}

/// Collapse JSON Schema combiners (`anyOf`/`oneOf`/`allOf`) to their first
/// branch throughout a tool-parameter schema.
///
/// The Antigravity Cloud Code backend forwards Claude tool calls through a
/// Gemini->Anthropic schema translation that rejects these combiners with
/// HTTP 400 ("input_schema: JSON schema is invalid. It must match JSON Schema
/// draft 2020-12"). Collapsing to the first branch preserves a usable, valid
/// schema (e.g. `anyOf: [string, array<string>]` becomes `string`) so the tool
/// call is accepted; the agent simply uses the primary branch's shape.
pub fn flatten_schema_combiners(schema: &Value) -> Value {
    match schema {
        Value::Object(map) => {
            for combiner in ["anyOf", "oneOf", "allOf"] {
                if let Some(Value::Array(branches)) = map.get(combiner)
                    && let Some(first) = branches.first()
                {
                    // Merge sibling keys (e.g. `description`) onto the chosen
                    // branch so we don't lose prompt-visible metadata.
                    let mut flattened = match flatten_schema_combiners(first) {
                        Value::Object(branch_map) => branch_map,
                        other => return other,
                    };
                    for (key, value) in map {
                        if key == combiner {
                            continue;
                        }
                        flattened
                            .entry(key.clone())
                            .or_insert_with(|| flatten_schema_combiners(value));
                    }
                    return Value::Object(flattened);
                }
            }
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                out.insert(key.clone(), flatten_schema_combiners(value));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(flatten_schema_combiners).collect()),
        _ => schema.clone(),
    }
}

#[cfg(test)]
mod endpoint_tests;
