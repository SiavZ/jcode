// Purpose: Resolve chat eligibility, image support and context limits for the active profile and model.
// Invariants: Preserve built-in routing prefixes and consult the catalog before applying context fallbacks.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/ollama_context.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
use super::*;

impl OpenRouterProvider {
    pub(super) fn model_config(
        &self,
        model: &str,
    ) -> Option<&jcode_base::config::NamedProviderModelConfig> {
        let profile = self.profile_id.as_deref()?;
        let model = model.trim();
        let model = model
            .split_once(':')
            .filter(|(prefix, _)| prefix.eq_ignore_ascii_case(profile))
            .map_or(model, |(_, model)| model);
        self.static_model_config.get(&model.to_ascii_lowercase())
    }

    pub(super) fn model_supports_chat(&self, model: &str) -> bool {
        self.model_config(model)
            .is_none_or(jcode_base::provider::named_provider_model_supports_chat)
    }

    fn profile_rejects_image_input(profile_id: Option<&str>) -> bool {
        matches!(profile_id, Some(id) if id.eq_ignore_ascii_case("deepseek") || id.eq_ignore_ascii_case("zai") || id.eq_ignore_ascii_case("vsllm"))
    }

    /// Strip a session-routing `<profile>:` prefix from a model spec.
    ///
    /// Session restore persists models as `<provider-key>:<model>` (see
    /// `MultiProvider::model_switch_request_for_session_*`). For a standalone
    /// `OpenRouterProvider` bound to a named OpenAI-compatible profile, that
    /// prefix is a routing token, not part of the model id, and must not reach
    /// the wire. We strip it when:
    /// - the spec has a `:` separator, and
    /// - the prefix is NOT a built-in routing prefix
    ///   (`explicit_model_provider_prefix`), and
    /// - the prefix matches either this provider's own `profile_id` or a known
    ///   built-in OpenAI-compatible profile id.
    ///
    /// Built-in routing prefixes (`claude:`, `openai:`, `copilot:`, ...) are
    /// left intact so switching the active provider from a saved session still
    /// round-trips verbatim.
    pub(super) fn strip_session_profile_prefix<'a>(&self, model: &'a str) -> &'a str {
        let Some((prefix, rest)) = model.split_once(':') else {
            return model;
        };
        if jcode_provider_core::explicit_model_provider_prefix(model).is_some() {
            return model;
        }
        let rest = rest.trim();
        if rest.is_empty() {
            return model;
        }
        let prefix = prefix.trim();
        let matches_known_profile = self
            .profile_id
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case(prefix))
            || openai_compatible_profile_by_id(prefix).is_some()
            // A user-defined named provider profile (`[providers.<name>]` in
            // config.toml) is also a valid session-routing prefix. The shared
            // server may boot via the deferred-auth path without binding this
            // provider's `profile_id`, so without this check a `<name>:` prefix
            // (e.g. `cline:`) would leak verbatim to the upstream API and be
            // rejected with a 404 model_not_found.
            || jcode_base::config::config()
                .providers
                .keys()
                .any(|id| id.eq_ignore_ascii_case(prefix));
        if matches_known_profile { rest } else { model }
    }

    pub(crate) fn filter_profile_chat_supported_models(&self, models: Vec<String>) -> Vec<String> {
        if self.profile_id.is_none() {
            return models;
        }

        models
            .into_iter()
            .filter(|model| self.model_supports_chat(model))
            .collect()
    }

    pub(super) fn current_model_id(&self) -> String {
        self.model
            .try_read()
            .map(|m| m.clone())
            .unwrap_or_else(|_| DEFAULT_MODEL.to_string())
    }

    pub(super) fn accepts_image_input(&self) -> bool {
        let raw_model = self.current_model_id();
        let model_id = self
            .strip_session_profile_prefix(&raw_model)
            .trim()
            .to_ascii_lowercase();
        if let Some(supports_images) = self.static_image_input_support.get(&model_id) {
            return *supports_images;
        }
        // The direct DeepSeek Flash aliases accept image_url parts (#1221).
        // Keep Pro and unverified models text-only, and let explicit per-model
        // input configuration above override this narrow built-in allowlist.
        if self
            .profile_id
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case("deepseek"))
        {
            return matches!(
                model_id.as_str(),
                "deepseek-flash" | "deepseek-v4-flash" | "deepseek-v4-flash-vision-exp"
            );
        }
        if Self::profile_rejects_image_input(self.profile_id.as_deref()) {
            return false;
        }

        // The catalog already states which modalities each model accepts, so
        // honour that before falling back to a per-provider guess. Without this
        // a vision-capable model on the native OpenRouter route is clamped to
        // text even though the provider advertised image input for it.
        if self.catalog_input_support(&model_id, "image") == Some(true) {
            return true;
        }

        // Direct OpenAI-compatible local providers such as Ollama and LM Studio
        // document image content support on /v1/chat/completions. We already
        // serialize image blocks using OpenAI's image_url content-part shape in
        // complete(), so advertise support for direct compatibility profiles.
        // Keep the legacy OpenRouter aggregator behavior unchanged here because
        // image availability is model/provider-route dependent there.
        !self.supports_provider_features
    }

    pub(super) fn model_supports_video_input(&self, model: &str) -> bool {
        // `name()` is always "openrouter" and routing features can be forced
        // on for arbitrary compatible endpoints. Neither proves this is the
        // actual OpenRouter service, which owns the video_url wire contract.
        if self.api_base != DEFAULT_API_BASE
            || self.builtin_azure
            || self
                .profile_id
                .as_deref()
                .is_some_and(|id| id != "openrouter")
        {
            return false;
        }
        let model = model.trim();
        self.catalog_input_support(model, "video")
            .unwrap_or_else(|| {
                // No catalog yet: allow only Google Gemini chat models, including
                // OpenRouter's floating ~google aliases and :variant suffixes.
                model
                    .trim_start_matches('~')
                    .strip_prefix("google/")
                    .is_some_and(|id| {
                        let id = id.split_once(':').map_or(id, |(base, _)| base);
                        jcode_base::provider::gemini::model_supports_video_input(id)
                    })
            })
    }

    pub(super) fn context_window_for_model(&self, raw_model: &str, provider: &str) -> usize {
        // Defensive: the runtime model may transiently carry a session-routing
        // `<profile>:<model>` prefix (e.g. right after session restore, before
        // set_model normalizes it). Strip it so the per-model context_window
        // lookups below hit on the bare model id instead of falling through to
        // the (large) provider default and over-budgeting the request. See #403.
        let model_id = self.strip_session_profile_prefix(raw_model).to_string();
        // A pinned variant suffix is routing syntax, not part of the catalog id.
        // OpenRouter's `/models` lists `stealth/space-bunny-alpha` while the pinned
        // runtime model is `stealth/space-bunny-alpha@Stealth`, so comparing only the
        // pinned form matched nothing and fell through to the 200K default even
        // though the catalog entry carries context_length 1000000. Try the base id too.
        let base_model_id = model_id
            .split_once('@')
            .map(|(b, _)| b)
            .filter(|b| !b.is_empty());
        // Try cached model data from OpenRouter API
        let cache = self.models_cache.try_read();
        if let Ok(cache) = cache
            && let Some(model) = std::iter::once(model_id.as_str())
                .chain(base_model_id)
                .find_map(|id| cache.models.iter().find(|m| m.id == id))
            && let Some(ctx) = model.context_length
        {
            return ctx as usize;
        }
        // A background/profile catalog refresh may have already persisted live
        // /models metadata before this provider instance has hydrated its
        // in-memory cache. Use that live catalog context length before falling
        // back to static defaults.
        if let Some(cache_entry) = self.load_usable_model_disk_cache_entry()
            && let Some(model) = std::iter::once(model_id.as_str())
                .chain(base_model_id)
                .find_map(|id| cache_entry.models.iter().find(|m| m.id == id))
            && let Some(ctx) = model.context_length
        {
            return ctx as usize;
        }
        let normalized_model_id = model_id.trim().to_ascii_lowercase();
        if let Some(limit) = self
            .model_config(&normalized_model_id)
            .and_then(|configured| configured.context_window)
        {
            return limit;
        }
        if let Some(limit) = self.static_context_limits.get(&normalized_model_id) {
            return *limit;
        }
        // Config loading seeds explicit per-model context windows here. They
        // must outrank built-in profile family guesses. See #1087.
        if let Some(limit) =
            jcode_base::provider::cached_context_limit_for_model(&normalized_model_id)
        {
            return limit;
        }
        // VSLLM's public catalog omits context limits, and its gateway can leave
        // oversized requests waiting on an upstream channel until they look like
        // connectivity failures. Keep the unverified default conservative while
        // allowing an explicit model/profile setting above to override it.
        if self.profile_id.as_deref().is_some_and(|id| {
            id.eq_ignore_ascii_case("vsllm") || id.eq_ignore_ascii_case("vsllm-api")
        }) {
            return 32_768;
        }
        // Ollama caps the served window server-side (OLLAMA_CONTEXT_LENGTH,
        // default 4096) and silently truncates anything longer, so a model's
        // advertised trained window is not a safe budget. Until the native-API
        // probe populates the catalog above, assume the conservative server
        // default rather than over-budgeting and losing conversation history.
        //
        // This must outrank the static open-weight family table below: that
        // table is what reported 262K for `qwen3:*` on Ollama while the server
        // was actually serving 4K. It stays *below* the live catalog and the
        // user's explicit per-model `context_window`, both of which are real
        // evidence about this endpoint.
        if super::ollama_context::is_ollama_api_base(&self.api_base, self.profile_id.as_deref())
            && !super::ollama_context::is_cloud_model(&model_id)
        {
            return super::ollama_context::OLLAMA_DEFAULT_SERVING_CONTEXT as usize;
        }
        if let Some(profile_id) = self.profile_id.as_deref()
            && let Some(limit) =
                jcode_base::provider_catalog::openai_compatible_profile_context_limit(
                    profile_id, &model_id,
                )
        {
            return limit;
        }
        jcode_provider_core::context_limit_for_model_with_provider(&model_id, Some(provider))
            .unwrap_or(jcode_provider_core::DEFAULT_CONTEXT_LIMIT)
    }
}
