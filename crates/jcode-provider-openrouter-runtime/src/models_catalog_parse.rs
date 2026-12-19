// Purpose: Normalize gateway model IDs, pricing, context limits and input modalities.
// Invariants: Reject catalogs without usable entries and confine Grok identifier precedence to its own payloads.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/models_catalog_parse.rs
// ├── crates/jcode-provider-openrouter-runtime/src/models_catalog_parse/tests.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/models_catalog_parse.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/models_catalog_parse/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/named_chat_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_input_modalities_tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_shape_tests.rs
//! Parsing of OpenAI-compatible `/v1/models` catalog responses.
//!
//! Kept separate from the provider runtime so the shape-tolerance rules for the
//! many gateways jcode speaks to (vLLM, llama.cpp, Ollama, LM Studio, vendor
//! clouds) live in one small, testable place.

use anyhow::{Context, Result};
use jcode_provider_openrouter::{ModelInfo, ModelPricing};
use serde_json::Value;

pub(crate) fn parse_openai_compatible_models_response(raw_body: &str) -> Result<Vec<ModelInfo>> {
    parse_models_response(raw_body, false)
}

/// Grok CLI entries may have a menu `id` distinct from the request `model`.
/// Match the official CLI's model/modelId/id precedence only on this route.
pub(crate) fn parse_grok_models_response(raw_body: &str) -> Result<Vec<ModelInfo>> {
    parse_models_response(raw_body, true)
}

fn parse_models_response(raw_body: &str, grok: bool) -> Result<Vec<ModelInfo>> {
    let value: Value = serde_json::from_str(raw_body)?;
    let items = match &value {
        Value::Array(items) => items,
        Value::Object(object) => object
            .get("data")
            .or_else(|| object.get("models"))
            .and_then(Value::as_array)
            .context("missing model array")?,
        _ => anyhow::bail!("model catalog response must be an object or array"),
    };

    let mut models = Vec::new();
    for item in items {
        let model = if grok {
            parse_grok_model_info_value(item)
        } else {
            parse_model_info_value(item)
        };
        if let Some(model) = model {
            models.push(model);
        }
    }

    if models.is_empty() {
        anyhow::bail!("model catalog response did not contain any valid model objects");
    }

    Ok(models)
}

fn parse_grok_model_info_value(value: &Value) -> Option<ModelInfo> {
    let object = value.as_object()?;
    let meta = object.get("_meta").and_then(Value::as_object);
    if object
        .get("hidden")
        .or_else(|| meta.and_then(|m| m.get("hidden")))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return None;
    }
    let id = [
        object.get("model"),
        object.get("modelId"),
        object.get("id"),
        meta.and_then(|m| m.get("model")),
        meta.and_then(|m| m.get("modelId")),
    ]
    .into_iter()
    .flatten()
    .find_map(Value::as_str)?;
    let mut normalized = object.clone();
    normalized.insert("id".into(), Value::String(id.to_string()));
    if let Some(context) = object
        .get("contextWindow")
        .or_else(|| object.get("context_window"))
        .or_else(|| {
            meta.and_then(|m| {
                m.get("contextWindow")
                    .or_else(|| m.get("totalContextTokens"))
            })
        })
    {
        normalized.insert("context_length".into(), context.clone());
    }
    parse_model_info_value(&Value::Object(normalized))
}

#[cfg(test)]
mod grok_tests {
    use super::*;

    #[test]
    fn native_grok_catalog_preserves_request_model_and_live_context() {
        let models = parse_grok_models_response(r#"{"data":[
            {"id":"menu-entry","model":"grok-future-release","name":"Future Grok","contextWindow":900000},
            {"modelId":"grok-next-code","context_window":700000},
            {"_meta":{"model":"grok-meta","totalContextTokens":600000}},
            {"model":"grok-hidden","hidden":true}
        ]}"#).unwrap();
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "grok-future-release");
        assert_eq!(models[0].name, "Future Grok");
        assert_eq!(models[0].context_length, Some(900_000));
        assert_eq!(models[1].id, "grok-next-code");
        assert_eq!(models[1].context_length, Some(700_000));
        assert_eq!(models[2].id, "grok-meta");
        assert_eq!(models[2].context_length, Some(600_000));
        // Standard APIs must continue treating id as the request identifier.
        let standard = parse_openai_compatible_models_response(
            r#"{"data":[{"id":"api-id","model":"metadata-model"}]}"#,
        )
        .unwrap();
        assert_eq!(standard[0].id, "api-id");
    }
}

pub(crate) fn parse_model_info_value(value: &Value) -> Option<ModelInfo> {
    let object = value.as_object()?;
    // Native Muse subscription catalog hides non-user-facing entries via
    // `metadata["muse-code"].is_hidden`. The field only appears on the native
    // shape; ordinary providers never set it, so filtering here cannot regress
    // them. Source: observed schema gh api repos/danzilberdan/opencode-muse/contents/src/oauth.ts
    if is_muse_hidden_model(object) {
        return None;
    }
    // Muse native entries that do not emit text (e.g. image-only output) are
    // not chat-completable and are hidden from the picker. The check only
    // applies when the native `metadata["muse-code"].modalities.output` array
    // is present; ordinary providers never set it.
    if is_muse_non_text_output(object) {
        return None;
    }
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| object.get("model").and_then(Value::as_str))
        .or_else(|| object.get("modelId").and_then(Value::as_str))
        .or_else(|| object.get("name").and_then(Value::as_str))?
        .to_string();
    // The native shape puts the display label in `metadata["muse-code"].name`
    // rather than a top-level `name`/`display_name`. Preserve it.
    let muse_display_name = object
        .get("metadata")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("muse-code"))
        .and_then(Value::as_object)
        .and_then(|mc| mc.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let name = muse_display_name.unwrap_or_else(|| {
        object
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| object.get("display_name").and_then(Value::as_str))
            .or_else(|| object.get("displayName").and_then(Value::as_str))
            .unwrap_or("")
            .to_string()
    });

    Some(ModelInfo {
        id,
        name,
        context_length: first_u64_field(
            object,
            &[
                "context_length",
                "context_window",
                "contextWindow",
                "context_size",
                "contextLength",
                "max_context_length",
                "maxModelLength",
                "max_model_len",
                "trainingContextLength",
            ],
        )
        // Native Muse shape nests the live window in
        // `metadata["muse-code"].limit.context` (and .output). Preserve it
        // verbatim; no fallback to `output` and no guessed default like
        // Wonder/Full (1_007_997) is synthesized here.
        .or_else(|| parse_muse_context_limit(object))
        // llama.cpp's /v1/models reports the serving context only inside
        // `meta` (`n_ctx`, with `n_ctx_train` as the trained maximum). Without
        // this, local llama.cpp models fall back to the generic 200K default
        // and the context gauge overstates the real window (issue #447).
        .or_else(|| {
            object
                .get("meta")
                .and_then(Value::as_object)
                .and_then(|meta| first_u64_field(meta, &["n_ctx", "n_ctx_train"]))
        }),
        pricing: parse_model_pricing(object.get("pricing")),
        created: object.get("created").and_then(value_as_u64),
        input: parse_input_modalities(object),
    })
}

fn is_muse_hidden_model(object: &serde_json::Map<String, Value>) -> bool {
    object
        .get("metadata")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("muse-code"))
        .and_then(Value::as_object)
        .and_then(|mc| mc.get("is_hidden"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn is_muse_non_text_output(object: &serde_json::Map<String, Value>) -> bool {
    let Some(outputs) = object
        .get("metadata")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("muse-code"))
        .and_then(Value::as_object)
        .and_then(|mc| mc.get("modalities"))
        .and_then(Value::as_object)
        .and_then(|m| m.get("output"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    if outputs.is_empty() {
        return false;
    }
    !outputs.iter().any(|value| {
        value
            .as_str()
            .map(|text| text.trim().eq_ignore_ascii_case("text"))
            .unwrap_or(false)
    })
}

fn parse_muse_context_limit(object: &serde_json::Map<String, Value>) -> Option<u64> {
    let mc = object
        .get("metadata")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("muse-code"))
        .and_then(Value::as_object)?;
    let limit = mc.get("limit")?.as_object()?;
    value_as_u64(limit.get("context")?)
}

/// Read the modalities a catalog entry declares for its input.
///
/// OpenRouter nests them under `architecture.input_modalities`; other
/// gateways that speak `/v1/models` use a flat `input_modalities` or `input`
/// key. The native Muse shape uses `metadata["muse-code"].modalities.input`
/// and `.output` (arrays of strings such as "text", "image"). Anything else
/// yields an empty list, which callers treat as "not declared" so a missing
/// field never becomes a capability claim.
pub(crate) fn parse_input_modalities(object: &serde_json::Map<String, Value>) -> Vec<String> {
    let declared = object
        .get("architecture")
        .and_then(Value::as_object)
        .and_then(|architecture| architecture.get("input_modalities"))
        .or_else(|| object.get("input_modalities"))
        .or_else(|| object.get("input"))
        .or_else(|| {
            object
                .get("metadata")
                .and_then(Value::as_object)
                .and_then(|meta| meta.get("muse-code"))
                .and_then(Value::as_object)
                .and_then(|mc| mc.get("modalities"))
                .and_then(Value::as_object)
                .and_then(|m| m.get("input"))
        });

    let Some(Value::Array(items)) = declared else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|modality| !modality.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

pub(crate) fn first_u64_field(
    object: &serde_json::Map<String, Value>,
    keys: &[&str],
) -> Option<u64> {
    keys.iter()
        .find_map(|key| object.get(*key).and_then(value_as_u64))
}

pub(crate) fn value_as_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse::<u64>().ok(),
        _ => None,
    }
}

pub(crate) fn value_as_pricing_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

pub(crate) fn parse_model_pricing(value: Option<&Value>) -> ModelPricing {
    let Some(Value::Object(object)) = value else {
        return ModelPricing::default();
    };

    ModelPricing {
        prompt: object
            .get("prompt")
            .or_else(|| object.get("input"))
            .and_then(value_as_pricing_string),
        completion: object
            .get("completion")
            .or_else(|| object.get("output"))
            .and_then(value_as_pricing_string),
        input_cache_read: object
            .get("input_cache_read")
            .or_else(|| object.get("cached_input"))
            .and_then(value_as_pricing_string),
        input_cache_write: object
            .get("input_cache_write")
            .and_then(value_as_pricing_string),
    }
}

#[cfg(test)]
mod tests;
