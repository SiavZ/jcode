// Purpose: Resolve token limits, extra body fields, prefill and provider-specific thinking controls.
// Invariants: Explicit overrides win over profile defaults and strict endpoints suppress unsupported thinking fields.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_detection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// └── crates/jcode-provider-openrouter-runtime/src/wire_cases_1_tests.rs
use super::*;

impl OpenRouterProvider {
    pub(super) fn configured_max_tokens(_profile_id: Option<&str>) -> Option<u32> {
        if let Ok(raw) = jcode_env::var("JCODE_OPENROUTER_MAX_TOKENS") {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                return None;
            }
            match trimmed.parse::<u32>() {
                Ok(0) => return None,
                Ok(value) => return Some(value),
                Err(_) => jcode_base::logging::warn(&format!(
                    "Ignoring invalid JCODE_OPENROUTER_MAX_TOKENS '{}'; expected a positive integer or auto",
                    raw
                )),
            }
        }

        None
    }

    /// Resolve extra request-body fields for an OpenAI-compatible/OpenRouter
    /// provider.
    ///
    /// Sources, in precedence order (later overrides earlier):
    /// 1. An optional named-profile `extra_body` config object.
    /// 2. The `JCODE_OPENAI_EXTRA_BODY` env var (or the same key inside the
    ///    profile's `.env` file), parsed as a JSON object string.
    ///
    /// This lets users inject non-standard parameters that some backends
    /// require, e.g. NVIDIA NIM DeepSeek-V4 reasoning models need
    /// `chat_template_kwargs = { "thinking": true, "reasoning_effort": "high" }`
    /// or they silently hang instead of responding (issue #341).
    ///
    /// Returns `None` when nothing is configured. Invalid input is logged and
    /// ignored rather than failing provider construction.
    pub(super) fn resolve_extra_body(
        config: Option<&serde_json::Value>,
        env_file: &str,
    ) -> Option<serde_json::Map<String, Value>> {
        let mut merged = serde_json::Map::new();

        if let Some(value) = config {
            match value.as_object() {
                Some(object) => {
                    for (key, val) in object {
                        merged.insert(key.clone(), val.clone());
                    }
                }
                None => jcode_base::logging::warn(
                    "Ignoring provider `extra_body`: expected a table/object of top-level request fields",
                ),
            }
        }

        if let Some(raw) = load_env_value_from_env_or_config("JCODE_OPENAI_EXTRA_BODY", env_file) {
            match serde_json::from_str::<Value>(&raw) {
                Ok(Value::Object(object)) => {
                    for (key, val) in object {
                        merged.insert(key, val);
                    }
                }
                Ok(_) => jcode_base::logging::warn(
                    "Ignoring JCODE_OPENAI_EXTRA_BODY: expected a JSON object string, e.g. {\"chat_template_kwargs\":{\"thinking\":true}}",
                ),
                Err(err) => jcode_base::logging::warn(&format!(
                    "Ignoring invalid JCODE_OPENAI_EXTRA_BODY JSON: {err}"
                )),
            }
        }

        if merged.is_empty() {
            None
        } else {
            Some(merged)
        }
    }

    /// Resolve the Kimi partial-mode thinking prefill for an
    /// OpenAI-compatible/OpenRouter provider.
    ///
    /// Sources, in precedence order:
    /// 1. Optional named-profile `thinking_prefill` / `prefill_name` config.
    /// 2. The `JCODE_KIMI_THINKING_PREFILL` / `JCODE_KIMI_PREFILL_NAME` env
    ///    vars (or the same keys inside the profile's `.env` file).
    ///
    /// Returns `(seed, name)`; both `None` when nothing is configured.
    pub(super) fn resolve_thinking_prefill(
        seed_config: Option<&str>,
        name_config: Option<&str>,
        env_file: &str,
    ) -> (Option<String>, Option<String>) {
        let seed = seed_config
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                load_env_value_from_env_or_config("JCODE_KIMI_THINKING_PREFILL", env_file)
                    .map(|raw| raw.trim().to_string())
                    .filter(|value| !value.is_empty())
            });
        let name = name_config
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                load_env_value_from_env_or_config("JCODE_KIMI_PREFILL_NAME", env_file)
                    .map(|raw| raw.trim().to_string())
                    .filter(|value| !value.is_empty())
            });
        (seed, name)
    }

    /// Provider-specific request fields that built-in profiles need by default.
    /// User-supplied `JCODE_OPENAI_EXTRA_BODY` values win.
    pub(super) fn with_profile_default_extra_body(
        profile_id: Option<&str>,
        extra: Option<serde_json::Map<String, Value>>,
    ) -> Option<serde_json::Map<String, Value>> {
        if profile_id != Some("venice") {
            return extra;
        }
        // Venice prepends its own system prompt unless told not to, which
        // would compete with jcode's agent instructions.
        let mut merged = extra.unwrap_or_default();
        let params = merged
            .entry("venice_parameters")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(params) = params.as_object_mut() {
            params
                .entry("include_venice_system_prompt")
                .or_insert(Value::Bool(false));
        }
        Some(merged)
    }

    /// Return true if this model is a Kimi K2/K2.5 variant (Moonshot).
    pub(super) fn is_kimi_model(model: &str) -> bool {
        jcode_provider_openrouter::is_kimi_model(model)
    }

    /// Return true when this request targets Moonshot's dedicated Kimi coding
    /// endpoint (`https://api.kimi.com/coding/v1`, default model
    /// `kimi-for-coding`). That endpoint enables thinking server-side and
    /// rejects any assistant tool-call message that lacks `reasoning_content`
    /// (issue #322). The endpoint's own model id (`kimi-for-coding`) is not
    /// caught by `is_kimi_model`, so detect it by profile/api-base/model.
    pub(super) fn is_kimi_coding_endpoint(&self, model: &str) -> bool {
        self.profile_id
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case("kimi"))
            || is_kimi_coding_api_base(&self.api_base)
            || is_kimi_model_name(model)
    }

    /// Parse thinking override from env. Values: "enabled"/"disabled"/"auto".
    /// Returns Some(true)=force enable, Some(false)=force disable, None=auto.
    pub(super) fn thinking_override() -> Option<bool> {
        let Ok(raw) = jcode_env::var("JCODE_OPENROUTER_THINKING") else {
            return None;
        };
        let value = raw.trim().to_lowercase();
        match value.as_str() {
            "enabled" | "enable" | "on" | "true" | "1" => Some(true),
            "disabled" | "disable" | "off" | "false" | "0" => Some(false),
            "auto" | "" => None,
            other => {
                jcode_base::logging::info(&format!(
                    "Warning: Unsupported JCODE_OPENROUTER_THINKING '{}'; expected enabled/disabled/auto",
                    other
                ));
                None
            }
        }
    }

    /// Detect providers that strictly enforce the OpenAI-compatible schema and
    /// reject the non-standard `reasoning_content` message field and top-level
    /// `thinking` request field. Mistral's API returns 422 "Extra inputs are
    /// not permitted" when either is present (issue #261).
    pub(super) fn strict_openai_schema_endpoint(profile_id: Option<&str>, api_base: &str) -> bool {
        if profile_id
            .map(|id| id.eq_ignore_ascii_case("mistral"))
            .unwrap_or(false)
        {
            return true;
        }
        api_base.to_ascii_lowercase().contains("mistral.ai")
    }
}
