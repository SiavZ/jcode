// Purpose: Normalize session provider keys and reconstruct switch requests from persisted model and route metadata.
// Invariants: Explicit model choices and upstream pins take precedence. Bare dual-auth keys retain automatic credential choice.
// Outbound module/file tree:
// crates/jcode-base/src/provider/selection/session.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/session.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/selection/session.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/selection/tests.rs
// ├── crates/jcode-base/src/provider/session_restore.rs
// ├── crates/jcode-base/src/provider/tests/openai_credentials.rs
// └── crates/jcode-base/src/provider/tests/route_transitions.rs
use super::*;

impl MultiProvider {
    /// Canonicalize a persisted session `provider_key` into the legacy
    /// vocabulary the reconstruction helpers below understand.
    ///
    /// Two vocabularies persist into sessions and must be treated as
    /// equivalent, otherwise the OAuth-vs-API-key auth mode is silently lost on
    /// restore/model-switch:
    ///
    /// - Legacy `/model` + login path: `claude` / `claude-api` / `openai` /
    ///   `openai-api`.
    /// - Structured model-route picker (`RouteSelection::stable_id`):
    ///   `claude-oauth` / `anthropic-api-key` / `openai-oauth` /
    ///   `openai-api-key`.
    ///
    /// Both encode the same auth route; we fold the picker forms back onto the
    /// canonical keys so a session whose `provider_key` is `anthropic-api-key`
    /// (and whose `route_api_method` was not also persisted, e.g. inherited by a
    /// child/forked session) still reconstructs the Anthropic API-key route
    /// instead of falling through to Auto (which prefers OAuth).
    pub(crate) fn canonical_session_provider_key(provider_key: &str) -> &str {
        // Fold any dual-auth (Anthropic/OpenAI OAuth-vs-API) alias onto its
        // canonical session key via the single shared parser, so this never
        // drifts from the route/runtime vocabularies. Non-dual keys pass through.
        if let Some(route) = jcode_provider_core::AuthRoute::parse(provider_key) {
            return route.session_provider_key();
        }
        provider_key.trim()
    }

    fn explicit_session_provider_key_for_model_request(model_request: &str) -> Option<String> {
        let model_request = model_request.trim();
        if let Some((prefix, rest)) = model_request.split_once(':') {
            let prefix = prefix.trim();
            if !prefix.is_empty() && !rest.trim().is_empty() {
                if jcode_provider_core::oauth_account_label(prefix).is_some() {
                    return Some(prefix.to_string());
                }
                // Dual-auth (Anthropic/OpenAI) prefixes fold onto their canonical
                // session key via the single shared parser.
                if let Some(route) = jcode_provider_core::AuthRoute::parse(prefix) {
                    return Some(route.session_provider_key().to_string());
                }
                match prefix {
                    "copilot" | "antigravity" | "gemini" | "cursor" | "bedrock" | "openrouter"
                    | "claude-code" => {
                        return Some(prefix.to_string());
                    }
                    _ => {
                        if crate::provider_catalog::resolve_openai_compatible_profile_selection(
                            prefix,
                        )
                        .is_some()
                            || crate::config::config().providers.contains_key(prefix)
                        {
                            return Some(prefix.to_string());
                        }
                    }
                }
            }
        }

        if model_request.contains('@') {
            return Some("openrouter".to_string());
        }

        None
    }

    pub fn session_provider_key_for_model_request(
        model_request: &str,
        provider_name: &str,
    ) -> Option<String> {
        if let Some(provider_key) =
            Self::explicit_session_provider_key_for_model_request(model_request)
        {
            return Some(provider_key);
        }

        Self::session_provider_key_from_provider_name(provider_name)
            .or_else(|| crate::session::derive_session_provider_key(provider_name))
    }

    pub fn session_provider_key_after_model_switch(
        model_request: &str,
        provider_name: &str,
        previous_provider_key: Option<&str>,
    ) -> Option<String> {
        if let Some(provider_key) =
            Self::explicit_session_provider_key_for_model_request(model_request)
        {
            return Some(provider_key);
        }

        if let Some(previous_provider_key) = previous_provider_key
            .map(str::trim)
            .filter(|provider_key| !provider_key.is_empty())
            && Self::session_provider_key_matches_provider_name(
                previous_provider_key,
                provider_name,
            )
        {
            return Some(previous_provider_key.to_string());
        }

        Self::session_provider_key_from_provider_name(provider_name)
            .or_else(|| crate::session::derive_session_provider_key(provider_name))
    }

    fn session_provider_key_from_provider_name(provider_name: &str) -> Option<String> {
        let normalized = provider_name.trim().to_ascii_lowercase();
        let key = match normalized.as_str() {
            "jcode" => "jcode",
            "anthropic" | "claude" | "claude cli" => "claude",
            "openai" => "openai",
            "github copilot" | "copilot" => "copilot",
            "openrouter" => "openrouter",
            "cursor" => "cursor",
            "gemini" | "google" => "gemini",
            "antigravity" => "antigravity",
            "bedrock" | "aws bedrock" => "bedrock",
            "" => return None,
            _ => return None,
        };
        Some(key.to_string())
    }

    fn session_provider_key_matches_provider_name(provider_key: &str, provider_name: &str) -> bool {
        let provider_key = if jcode_provider_core::oauth_account_label(provider_key).is_some() {
            provider_key
                .split_once('@')
                .map(|(method, _)| method)
                .unwrap_or(provider_key)
        } else {
            provider_key
        };
        let provider_key = Self::canonical_session_provider_key(provider_key.trim());
        let Some(derived) = Self::session_provider_key_from_provider_name(provider_name)
            .or_else(|| crate::session::derive_session_provider_key(provider_name))
        else {
            return false;
        };
        match derived.as_str() {
            "claude" => matches!(
                provider_key,
                "claude" | "claude-oauth" | "claude-api" | "anthropic"
            ),
            "openai" => matches!(provider_key, "openai" | "openai-oauth" | "openai-api"),
            "openrouter" => {
                provider_key == "openrouter"
                    || crate::provider_catalog::resolve_openai_compatible_profile_selection(
                        provider_key,
                    )
                    .is_some()
                    || crate::config::config().providers.contains_key(provider_key)
            }
            other => provider_key == other,
        }
    }

    pub fn model_switch_request_for_session_model(
        model: &str,
        provider_key: Option<&str>,
    ) -> String {
        let model = model.trim();
        if model.is_empty() {
            return String::new();
        }

        if crate::provider::explicit_model_provider_prefix(model).is_some() {
            return model.to_string();
        }
        if model
            .split_once(':')
            .is_some_and(|(method, _)| jcode_provider_core::oauth_account_label(method).is_some())
        {
            return model.to_string();
        }

        // An `@provider` suffix is an explicit OpenRouter upstream pin. It is
        // stronger route identity than older/stale `provider_key` metadata.
        // In particular, sessions created through the public CLI could retain
        // an `openai-api` key from process-level runtime state while correctly
        // persisting `z-ai/glm-5.2@Novita` as their model. Restoring through the
        // stale key sent the pinned model to OpenAI and left the resumed run on
        // its default model instead. Reconstruct the explicit OpenRouter route
        // first so both the provider and pin survive resume.
        if model.contains('@') {
            return format!("openrouter:{model}");
        }

        if let Some((prefix, rest)) = model.split_once(':') {
            let prefix = prefix.trim();
            if !prefix.is_empty() && !rest.trim().is_empty() {
                if crate::config::config().providers.contains_key(prefix) {
                    return model.to_string();
                }
                if let Some(profile) =
                    crate::provider_catalog::resolve_openai_compatible_profile_selection(prefix)
                {
                    return format!("{}:{}", profile.id, rest.trim());
                }
            }
        }

        let Some(provider_key) = provider_key
            .map(str::trim)
            .filter(|provider_key| !provider_key.is_empty())
        else {
            return model.to_string();
        };
        if jcode_provider_core::oauth_account_label(provider_key).is_some() {
            return format!("{provider_key}:{model}");
        }
        // Dual-auth keys map to a model prefix via the single shared parser,
        // keeping the emitted prefix in lockstep with the parsers.
        //
        // Only an *explicitly credential-pinned* key may emit a pinning prefix.
        // A bare `claude` / `anthropic` / `openai` key is what
        // `derive_session_provider_key` writes for any Anthropic/OpenAI session,
        // including ones running in automatic credential mode. Folding those
        // onto `claude-oauth:` / `openai-oauth:` turned "auto" into a hard OAuth
        // pin on restore, which disabled the runtime's API-key fallback and made
        // every turn fail with "OAuth token is expired and refresh failed" even
        // though a working API key was configured.
        //
        // Deliberate picks stay unambiguous because `session_provider_key`
        // spells the OAuth routes out (`claude-oauth` / `openai-oauth`) rather
        // than reusing the bare provider name.
        if let Some(route) =
            jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(provider_key)
        {
            return format!("{}:{model}", route.model_prefix());
        }
        if let Some(route) = jcode_provider_core::AuthRoute::parse(provider_key) {
            // Bare provider key: route to the provider without pinning a
            // credential so automatic OAuth -> API-key fallback stays available.
            return format!("{}:{model}", route.provider.bare_model_prefix());
        }

        // Fold the remaining picker vocabulary onto the canonical keys
        // (non-dual-auth providers and OpenAI-compatible profiles).
        let provider_key = Self::canonical_session_provider_key(provider_key);

        match provider_key {
            "copilot" | "antigravity" | "gemini" | "cursor" | "bedrock" | "openrouter"
            | "claude-code" => format!("{provider_key}:{model}"),
            _ => {
                if crate::config::config().providers.contains_key(provider_key) {
                    format!("{provider_key}:{model}")
                } else if let Some(profile) =
                    crate::provider_catalog::resolve_openai_compatible_profile_selection(
                        provider_key,
                    )
                {
                    format!("{}:{model}", profile.id)
                } else {
                    model.to_string()
                }
            }
        }
    }

    pub fn model_switch_request_for_session_route(
        model: &str,
        provider_key: Option<&str>,
        route_api_method: Option<&str>,
    ) -> String {
        let model = model.trim();
        if model.is_empty() {
            return String::new();
        }
        // A worker model override can carry its own transport while the child
        // still has its parent's saved route. Honor the explicit model first.
        if crate::provider::explicit_model_provider_prefix(model).is_some()
            || model.split_once(':').is_some_and(|(method, _)| {
                jcode_provider_core::oauth_account_label(method).is_some()
            })
        {
            return model.to_string();
        }
        if let Some((prefix, rest)) = model.split_once(':')
            && !prefix.trim().is_empty()
            && !rest.trim().is_empty()
        {
            // Named profiles own their exact keys, including catalog aliases.
            // Runtime profile lookup requires a canonical catalog id.
            if crate::config::config().providers.contains_key(prefix) {
                return model.to_string();
            }
            if let Some(profile) =
                crate::provider_catalog::resolve_openai_compatible_profile_selection(prefix)
            {
                return format!("{}:{}", profile.id, rest.trim());
            }
        }
        // A confirmed method owns the full model ID, including any @ suffix.
        // Without a method the session-model resolver handles OpenRouter pins.
        if let Some(api_method) = route_api_method
            .map(str::trim)
            .filter(|api_method| !api_method.is_empty())
        {
            if jcode_provider_core::oauth_account_label(api_method).is_some() {
                return format!("{api_method}:{model}");
            }
            // Antigravity's official ACP transport persists the generic `acp`
            // route method, so resolve it with the session's provider key.
            // Otherwise a `gemini-*` model restores as a bare id and lands on
            // the Gemini runtime instead of Antigravity.
            match ModelRouteApiMethod::parse_for_provider(api_method, provider_key.unwrap_or("")) {
                ModelRouteApiMethod::JcodeSubscription => return model.to_string(),
                ModelRouteApiMethod::GrokBuild => {
                    return crate::provider::grok_build_model_spec(model);
                }
                ModelRouteApiMethod::ClaudeCode { .. } => {
                    return jcode_provider_core::claude_code_model_spec(model);
                }
                ModelRouteApiMethod::ClaudeOAuth => return format!("claude-oauth:{model}"),
                ModelRouteApiMethod::AnthropicApiKey => return format!("claude-api:{model}"),
                ModelRouteApiMethod::OpenAIOAuth => return format!("openai-oauth:{model}"),
                ModelRouteApiMethod::OpenAIApiKey => return format!("openai-api:{model}"),
                ModelRouteApiMethod::OpenRouter => return format!("openrouter:{model}"),
                ModelRouteApiMethod::OpenAiCompatible {
                    profile_id: Some(profile_id),
                } => return format!("{profile_id}:{model}"),
                ModelRouteApiMethod::Copilot => return format!("copilot:{model}"),
                ModelRouteApiMethod::Cursor => return format!("cursor:{model}"),
                ModelRouteApiMethod::Bedrock => return format!("bedrock:{model}"),
                ModelRouteApiMethod::Antigravity => return format!("antigravity:{model}"),
                ModelRouteApiMethod::OpenAiCompatible { profile_id: None }
                | ModelRouteApiMethod::GeminiApiKey
                | ModelRouteApiMethod::CodeAssistOAuth
                | ModelRouteApiMethod::RemoteCatalog
                | ModelRouteApiMethod::Current
                | ModelRouteApiMethod::Other(_) => {}
            }
        }

        if provider_key.is_some_and(|key| key == "claude-code" || key.starts_with("claude-code:")) {
            return jcode_provider_core::claude_code_model_spec(model);
        }
        Self::model_switch_request_for_session_model(model, provider_key)
    }
}
