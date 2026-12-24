// Purpose: Resolve cache routing, reasoning effort, output limits, compaction thresholds and service tiers for the selected model.
// Invariants: Preserve swarm mode until request construction. Validate explicit effort against advertised options and omit unsupported configured tiers.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-core/src/service_tier.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_owned_request_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cache_affinity.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cancelled_replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_budget_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/reasoning_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/request_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/terminal_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// └── crates/jcode-provider-openai-runtime/src/tenant.rs
use super::*;

impl OpenAIProvider {
    pub(super) fn cache_routing_key(&self) -> String {
        self.prompt_cache_key.clone().unwrap_or_else(|| {
            self.cache_session_id
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        })
    }

    pub(super) fn effective_prompt_cache_retention<'a>(
        model_id: &str,
        configured: Option<&'a str>,
    ) -> Option<&'a str> {
        jcode_base::provider::openai::effective_prompt_cache_retention(model_id, configured)
    }

    pub(super) fn supports_service_tier(&self, model: &str, tier: &str) -> bool {
        if tier == "flex" {
            return true;
        }
        let model = jcode_provider_core::model_id::canonical(model);
        let tiers = self
            .model_service_tiers
            .read()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(advertised) = tiers
            .get(&model)
            .or_else(|| tiers.get(jcode_provider_core::model_id::slash_base(&model)))
        {
            return advertised.iter().any(|id| id == tier);
        }
        tier != "ultrafast"
            || jcode_provider_core::service_tier::openai_model_supports_ultrafast(&model)
    }

    pub(super) fn effective_service_tier(&self, model: &str) -> Option<String> {
        self.service_tier
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .filter(|tier| self.supports_service_tier(model, tier))
    }

    pub(super) fn warn_unsupported_service_tier(&self) {
        let model = self.current_model();
        let stored = self
            .service_tier
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(tier) = stored.filter(|tier| !self.supports_service_tier(&model, tier)) {
            jcode_base::logging::warn(&format!(
                "OpenAI model '{model}' does not advertise configured service tier '{tier}'; omitting it from requests (configuration unchanged)"
            ));
        }
    }

    pub(super) fn normalize_reasoning_effort(raw: &str) -> Option<String> {
        let value = raw.trim().to_lowercase();
        if value.is_empty() {
            return None;
        }
        match value.as_str() {
            // `swarm` is a UI sentinel meaning "configured root effort + use the swarm tool".
            // We keep it stored so the UI/session reflect it and the agent appends
            // the swarm reminder to user messages; it is translated to a real
            // effort at request time by `api_reasoning_effort`.
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "persistent"
            | "swarm" => Some(value),
            other => {
                jcode_base::logging::info(&format!(
                    "Warning: Ignoring unsupported OpenAI reasoning effort '{}'; expected none|minimal|low|medium|high|xhigh|max|persistent|swarm.",
                    other
                ));
                None
            }
        }
    }

    /// Default reasoning effort to apply when the user has *not* explicitly
    /// configured one. GPT-5.6 Sol defaults to `low`: it is strong enough at
    /// low effort for day-to-day coding/agentic work, and users can cycle up
    /// when they want deeper reasoning. Every other model keeps the model's
    /// own API-side default (no forced effort).
    pub(super) fn default_reasoning_effort_for_model(model: &str) -> Option<String> {
        if let Some((_, power)) = jcode_base::provider::chatgpt_web::legacy_web_alias(model) {
            return Some(power.to_string());
        }
        if is_chatgpt_web_model(model) {
            return jcode_base::provider::chatgpt_web::cached_reasoning_options(model)
                .iter()
                .any(|effort| effort.available && effort.value == "medium")
                .then(|| "medium".to_string());
        }
        let key = jcode_provider_core::model_id::canonical(model);
        if jcode_provider_core::reasoning::supports_openai_persistent(&key) {
            Some("persistent".into())
        } else if key.starts_with("gpt-5.6-sol") {
            Some("low".to_string())
        } else {
            None
        }
    }

    pub(super) fn efforts_for_model(&self, model: &str) -> Vec<&'static str> {
        super::openai_stream_runtime::native_available_efforts(model, &self.model_reasoning_efforts)
    }

    // Resolve defaults on use, never storing them as user choices across model changes.
    pub(super) fn effective_effort_for_model(&self, model: &str) -> Option<String> {
        let selected = self
            .reasoning_effort
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        selected.or_else(|| {
            // ChatGPT web models keep their own cached-option defaults.
            if is_chatgpt_web_model(model)
                || jcode_base::provider::chatgpt_web::legacy_web_alias(model).is_some()
            {
                return Self::default_reasoning_effort_for_model(model);
            }
            jcode_provider_core::reasoning::preferred_openai_effort(&self.efforts_for_model(model))
                .map(str::to_owned)
        })
    }

    pub(super) fn revalidate_reasoning_effort(&self) {
        let current = self
            .reasoning_effort
            .read()
            .map(|effort| effort.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
        let Some(current) = current else {
            return;
        };
        if jcode_base::prompt::is_swarm_effort(&current)
            || self.supported_efforts().contains(&current.as_str())
        {
            return;
        }
        jcode_base::logging::info(&format!(
            "Clearing OpenAI reasoning effort '{}' because model '{}' does not advertise it",
            current,
            self.current_model()
        ));
        match self.reasoning_effort.write() {
            Ok(mut effort) => *effort = None,
            Err(poisoned) => *poisoned.into_inner() = None,
        }
    }

    /// Resolve swarm effort only at the wire boundary, preserving the stored mode.
    pub(super) fn api_reasoning_effort(&self, effort: Option<&str>) -> Option<String> {
        self.api_reasoning_effort_with_swarm_root(
            effort,
            effort.and_then(jcode_base::prompt::swarm_root_reasoning_effort),
        )
    }

    pub(super) fn api_reasoning_effort_with_swarm_root(
        &self,
        effort: Option<&str>,
        swarm_root: Option<&str>,
    ) -> Option<String> {
        let effort = effort?;
        if !jcode_base::prompt::is_swarm_effort(effort) {
            return Some(effort.to_string());
        }
        let resolved = swarm_root.unwrap_or("max");
        let available = self.supported_efforts();
        let ladder = jcode_provider_core::OPENAI_SELECTABLE_EFFORTS;
        let requested = ladder.iter().position(|e| *e == resolved)?;
        // Preserve the old strongest-advertised mapping for max. For lower
        // configured levels prefer the closest supported level at or below it,
        // falling back to the minimum on models with a restricted ladder.
        ladder[..=requested]
            .iter()
            .rev()
            .find(|candidate| available.contains(candidate))
            .or_else(|| {
                ladder.iter().find(|candidate| {
                    !jcode_base::prompt::is_swarm_effort(candidate) && available.contains(candidate)
                })
            })
            .map(|effort| (*effort).to_string())
    }

    pub(super) fn native_compaction_threshold_for_context_window(
        &self,
        context_window: usize,
    ) -> Option<usize> {
        if self.native_compaction_mode != OpenAINativeCompactionMode::Auto {
            return None;
        }
        Some(
            self.native_compaction_threshold_tokens
                .max(1000)
                .min(context_window.max(1000)),
        )
    }

    pub(super) fn parse_max_output_tokens(raw: Option<&str>) -> Option<u32> {
        let raw = match raw {
            Some(value) => value.trim(),
            None => return Some(DEFAULT_MAX_OUTPUT_TOKENS),
        };
        if raw.is_empty() {
            return Some(DEFAULT_MAX_OUTPUT_TOKENS);
        }
        match raw.parse::<u32>() {
            Ok(0) => None,
            Ok(value) => Some(value),
            Err(_) => {
                jcode_base::logging::warn(&format!(
                    "Invalid JCODE_OPENAI_MAX_OUTPUT_TOKENS='{}'; using default {}",
                    raw, DEFAULT_MAX_OUTPUT_TOKENS
                ));
                Some(DEFAULT_MAX_OUTPUT_TOKENS)
            }
        }
    }

    pub(super) fn normalize_service_tier(raw: &str) -> Result<Option<String>> {
        let value = raw.trim().to_ascii_lowercase();
        if value.is_empty() {
            return Ok(None);
        }

        match value.as_str() {
            "fast" | "priority" => Ok(Some("priority".to_string())),
            "ultrafast" | "ultra" | "ultra-fast" => Ok(Some("ultrafast".to_string())),
            "flex" => Ok(Some("flex".to_string())),
            "default" | "auto" | "none" | "off" | "standard" => Ok(None),
            other => anyhow::bail!(
                "Unsupported OpenAI service tier '{}'; expected priority|fast|ultrafast|flex|standard|default|off",
                other
            ),
        }
    }

    pub(super) fn load_service_tier(raw: Option<&str>) -> Option<String> {
        let raw = raw?;
        match Self::normalize_service_tier(raw) {
            Ok(value) => value,
            Err(err) => {
                jcode_base::logging::warn(&format!(
                    "{}; ignoring configured service tier override",
                    err
                ));
                None
            }
        }
    }

    pub(super) fn load_max_output_tokens() -> Option<u32> {
        let raw = configured_value("JCODE_OPENAI_MAX_OUTPUT_TOKENS");
        let parsed = Self::parse_max_output_tokens(raw.as_deref());
        if raw.is_some() {
            match parsed {
                Some(value) => jcode_base::logging::info(&format!(
                    "OpenAI max_output_tokens configured to {}",
                    value
                )),
                None => jcode_base::logging::info(
                    "OpenAI max_output_tokens disabled (JCODE_OPENAI_MAX_OUTPUT_TOKENS=0)",
                ),
            }
        }
        parsed
    }

    pub(super) fn effective_reasoning_effort(&self) -> Option<String> {
        // Surface the *effective* effort so the UI/status reflects the same
        // default the request builder applies when the user has not picked one.
        self.effective_effort_for_model(&self.current_model())
    }

    pub(super) fn supported_efforts(&self) -> Vec<&'static str> {
        if is_chatgpt_web_model(&self.current_model()) {
            if let Some((_, power)) =
                jcode_base::provider::chatgpt_web::legacy_web_alias(&self.current_model())
            {
                return vec![power, "swarm"];
            }
            let mut efforts: Vec<&'static str> =
                jcode_base::provider::chatgpt_web::cached_reasoning_options(&self.current_model())
                    .into_iter()
                    .filter(|option| option.available)
                    .filter_map(|option| {
                        jcode_provider_core::canonical_reasoning_effort(&option.value)
                    })
                    .collect();
            efforts.push("swarm");
            return efforts;
        }
        super::openai_stream_runtime::native_available_efforts(
            &self.current_model(),
            &self.model_reasoning_efforts,
        )
    }

    pub(super) fn select_reasoning_effort(&self, effort: &str) -> Result<()> {
        let requested = effort.trim().to_ascii_lowercase();
        if !requested.is_empty()
            && requested != "persistent"
            && jcode_provider_core::canonical_reasoning_effort(&requested).is_none()
            && !jcode_base::prompt::is_swarm_effort(&requested)
        {
            anyhow::bail!(
                "Unsupported OpenAI reasoning effort '{}'; expected none|minimal|low|medium|high|xhigh|max|persistent|swarm",
                effort
            );
        }
        let normalized = Self::normalize_reasoning_effort(effort);
        if let Some(requested) = normalized.as_deref()
            && !jcode_base::prompt::is_swarm_effort(requested)
        {
            let available = self.supported_efforts();
            if !available.contains(&requested) {
                anyhow::bail!(
                    "OpenAI reasoning effort '{}' is not supported by model '{}' (available: {})",
                    requested,
                    self.current_model(),
                    available
                        .into_iter()
                        .filter(|effort| !jcode_base::prompt::is_swarm_effort(effort))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
        match self.reasoning_effort.write() {
            Ok(mut guard) => {
                *guard = normalized;
                Ok(())
            }
            Err(poisoned) => {
                *poisoned.into_inner() = normalized;
                Ok(())
            }
        }
    }
}
