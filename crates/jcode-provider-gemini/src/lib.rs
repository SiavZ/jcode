// Purpose: Expose Gemini request and response types, normalize function schemas and order discovered model IDs alongside fallback aliases.
// Invariants: Keep valid future model names, attribute only returned model versions and preserve missing token counters.
// Outbound module/file tree:
// crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-provider-gemini/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini/src/interactions.rs
// ├── crates/jcode-provider-gemini/src/onboarding.rs
// ├── crates/jcode-provider-gemini/src/stream.rs
// ├── crates/jcode-provider-gemini/src/thinking.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-base/src/provider/gemini.rs
// ├── crates/jcode-provider-antigravity/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-gemini-runtime/src/wire_tests.rs
// ├── crates/jcode-provider-gemini-runtime/tests/every_provider_sends_clean_schemas.rs
// ├── crates/jcode-provider-gemini-runtime/tests/mcp_schema_end_to_end.rs
// ├── crates/jcode-provider-gemini/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini/src/interactions.rs
// ├── crates/jcode-provider-gemini/src/stream.rs
// ├── crates/jcode-provider-gemini/src/stream/sse.rs
// └── crates/jcode-provider-gemini/src/stream/tests.rs
#![deny(unsafe_code)]
use jcode_message_types::ToolDefinition;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

mod contents;
pub mod interactions;
mod onboarding;
pub mod stream;
mod thinking;

pub use contents::*;
pub use onboarding::*;
pub use thinking::*;

// Non-dated server-side alias: always resolves to the newest stable pro
// model, so the default can never go stale or 404 into a downgrade chain
// (2026-09-19: a transient NOT_FOUND on gemini-3.1-pro-preview silently
// pinned every session to gemini-2.5-pro for days).
pub const DEFAULT_MODEL: &str = "gemini-pro-latest";
pub const AVAILABLE_MODELS: &[&str] = &[
    "gemini-pro-latest",
    "gemini-flash-latest",
    "gemini-3.1-pro-preview",
    "gemini-3-pro-preview",
    "gemini-3-flash-preview",
    "gemini-2.5-pro",
    "gemini-2.5-flash",
    "gemini-2.0-flash",
    "gemini-1.5-pro",
    "gemini-1.5-flash",
];
pub const FALLBACK_MODELS: &[&str] = &[
    "gemini-pro-latest",
    "gemini-3.1-pro-preview",
    "gemini-3-pro-preview",
    "gemini-2.5-pro",
    "gemini-3-flash-preview",
    "gemini-2.5-flash",
    "gemini-2.0-flash",
];
pub const CODE_ASSIST_ENDPOINT: &str = "https://cloudcode-pa.googleapis.com";
pub const CODE_ASSIST_API_VERSION: &str = "v1internal";
/// Official Gemini Developer API (Google AI Studio) endpoint. Used when an API
/// key is configured instead of OAuth Code Assist credentials.
pub const GEMINI_API_ENDPOINT: &str = "https://generativelanguage.googleapis.com";
pub const GEMINI_API_VERSION: &str = "v1beta";

#[derive(Debug, Clone, Serialize)]
pub struct CodeAssistGenerateRequest {
    pub model: String,
    pub project: String,
    pub user_prompt_id: String,
    pub request: VertexGenerateContentRequest,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VertexGenerateContentRequest {
    pub contents: Vec<GeminiContent>,
    #[serde(rename = "systemInstruction", skip_serializing_if = "Option::is_none")]
    pub system_instruction: Option<GeminiContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<GeminiTool>>,
    #[serde(rename = "toolConfig", skip_serializing_if = "Option::is_none")]
    pub tool_config: Option<GeminiToolConfig>,
    #[serde(rename = "generationConfig", skip_serializing_if = "Option::is_none")]
    pub generation_config: Option<GeminiGenerationConfig>,
    #[serde(rename = "session_id", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

pub fn build_tools(tools: &[ToolDefinition]) -> Option<Vec<GeminiTool>> {
    if tools.is_empty() {
        return None;
    }

    Some(vec![GeminiTool {
        function_declarations: tools
            .iter()
            .map(|tool| GeminiFunctionDeclaration {
                name: tool.name.clone(),
                // Prompt-visible. Approximate token cost for this field:
                // tool.description_token_estimate().
                description: tool.description.clone(),
                parameters: gemini_compatible_schema(&tool.input_schema),
            })
            .collect(),
    }])
}

/// Normalize a tool-parameter schema for Gemini `generateContent`, which
/// accepts only an OpenAPI 3.0 subset and rejects the whole request with
/// HTTP 400 ("Unknown name ... Cannot find field") over a single draft-style
/// keyword anywhere in any tool.
///
/// The accepted subset, the recursion, and the structural rewrites (dangling
/// `required` pruning for #655, `const` -> `enum`) all live in
/// `jcode-schema-dialect` so that every provider shares one implementation and
/// one set of regression tests. See that crate's docs for why this is an
/// allow-list: a deny-list can only contain keywords that have already taken
/// the provider down for somebody.
pub fn gemini_compatible_schema(schema: &Value) -> Value {
    jcode_schema_dialect::normalize(schema, &jcode_schema_dialect::registry::GEMINI)
}

#[derive(Debug, Clone, Serialize)]
pub struct GeminiTool {
    #[serde(rename = "functionDeclarations")]
    pub function_declarations: Vec<GeminiFunctionDeclaration>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GeminiFunctionDeclaration {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiToolConfig {
    pub function_calling_config: GeminiFunctionCallingConfig,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiFunctionCallingConfig {
    pub mode: &'static str,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeAssistGenerateResponse {
    #[serde(default)]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub response: Option<VertexGenerateContentResponse>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VertexGenerateContentResponse {
    /// Actual upstream model identifier, when supplied by the response.
    #[serde(default)]
    pub model_version: Option<String>,
    #[serde(default)]
    pub candidates: Option<Vec<GeminiCandidate>>,
    #[serde(default)]
    pub prompt_feedback: Option<GeminiPromptFeedback>,
    #[serde(default)]
    pub usage_metadata: Option<GeminiUsageMetadata>,
}

impl CodeAssistGenerateResponse {
    /// Never infer attribution from a requested model or a catalog alias.
    pub fn resolved_model_event(&self) -> Option<jcode_message_types::StreamEvent> {
        let model = self.response.as_ref()?.model_version.as_ref()?;
        if model.trim().is_empty() {
            return None;
        }
        Some(jcode_message_types::StreamEvent::ResolvedModel {
            model: model.clone(),
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiCandidate {
    #[serde(default)]
    pub content: Option<GeminiContent>,
    #[serde(default)]
    pub finish_reason: Option<String>,
    #[serde(default)]
    pub finish_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiPromptFeedback {
    #[serde(default)]
    pub block_reason: Option<String>,
    #[serde(default)]
    pub block_reason_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiUsageMetadata {
    #[serde(default)]
    pub prompt_token_count: Option<u64>,
    #[serde(default)]
    pub tool_use_prompt_token_count: Option<u64>,
    #[serde(default)]
    pub candidates_token_count: Option<u64>,
    #[serde(default)]
    pub thoughts_token_count: Option<u64>,
    #[serde(default)]
    pub cached_content_token_count: Option<u64>,
}

impl GeminiUsageMetadata {
    /// Tool-use prompts are input tokens, separate from the ordinary prompt.
    pub fn input_token_count(&self) -> Option<u64> {
        match (self.prompt_token_count, self.tool_use_prompt_token_count) {
            (Some(prompt), Some(tool_use)) => Some(prompt.saturating_add(tool_use)),
            (prompt, tool_use) => prompt.or(tool_use),
        }
    }

    /// Billable output includes candidates and thinking tokens.
    /// Do not infer output from totalTokenCount, which includes tool-use prompts.
    pub fn output_token_count(&self) -> Option<u64> {
        match (self.candidates_token_count, self.thoughts_token_count) {
            (Some(candidates), Some(thoughts)) => Some(candidates.saturating_add(thoughts)),
            (candidates, thoughts) => candidates.or(thoughts),
        }
    }
}

pub fn gemini_fallback_models(current_model: &str) -> Vec<&'static str> {
    FALLBACK_MODELS
        .iter()
        .copied()
        .filter(|candidate| !candidate.eq_ignore_ascii_case(current_model))
        .collect()
}

pub fn merge_gemini_model_lists(models: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut preferred = Vec::new();

    for known in AVAILABLE_MODELS {
        if models.iter().any(|model| model == known) && seen.insert((*known).to_string()) {
            preferred.push((*known).to_string());
        }
    }

    let mut extras: Vec<String> = models
        .into_iter()
        .map(|model| model.trim().to_string())
        .filter(|model| is_gemini_model_id(model) && seen.insert(model.clone()))
        .collect();
    extras.sort();
    preferred.extend(extras);
    preferred
}

pub fn extract_gemini_model_ids(value: &Value) -> Vec<String> {
    let mut found = HashSet::new();
    collect_gemini_model_ids(value, &mut found);
    merge_gemini_model_lists(found.into_iter().collect())
}

fn collect_gemini_model_ids(value: &Value, found: &mut HashSet<String>) {
    match value {
        Value::String(raw) => {
            let trimmed = raw.trim();
            if is_gemini_model_id(trimmed) {
                found.insert(trimmed.to_string());
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_gemini_model_ids(item, found);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                collect_gemini_model_ids(item, found);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

pub fn is_gemini_model_id(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && trimmed.starts_with("gemini-")
        && trimmed
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_'))
}

/// Gemini chat models accept inline video, unlike dedicated image, speech,
/// and embedding variants. Prefer explicit catalog modalities when available.
pub fn model_supports_video_input(model: &str) -> bool {
    let model = model.trim().trim_start_matches("models/");
    is_gemini_model_id(model)
        && !model.split('-').any(|part| {
            matches!(
                part,
                "image" | "banana" | "tts" | "transcribe" | "audio" | "embedding"
            )
        })
}

#[cfg(test)]
#[path = "gemini_tests.rs"]
mod tests;
