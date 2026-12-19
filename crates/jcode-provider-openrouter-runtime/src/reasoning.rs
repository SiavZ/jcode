// Purpose: Resolve model and profile effort ladders and translate selections into request fields.
// Invariants: Respect explicit capability settings and keep the stored swarm mode intact during wire translation.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_requests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_wire.rs
// └── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
use super::*;

impl OpenRouterProvider {
    /// Apply a real (already resolved) effort without changing the stored swarm mode.
    pub(super) fn apply_resolved_reasoning_effort(
        &self,
        request: &mut Value,
        effort: &str,
        strict_openai_schema: bool,
    ) -> bool {
        // Swarm resolves its global default after selection; respect the model's ladder too.
        if self.configured_reasoning_efforts().is_some()
            && !self.selectable_efforts().contains(&effort)
        {
            return false;
        }
        if self.supports_deepseek_reasoning_effort() {
            let effort = match effort {
                "minimal" => "low",
                "xhigh" => "high",
                other => other,
            };
            // Opted-in compatible endpoints may require explicit `none` to disable thinking.
            // Preserve omission for built-in and heuristic provider contracts.
            if effort == "none" && self.reasoning_effort_support != Some(true) {
                return false;
            }
            request["reasoning_effort"] = serde_json::json!(effort);
        } else if self.supports_openai_reasoning_effort() {
            // Strict endpoints such as Mistral reject the UX alias `max`.
            let effort = if strict_openai_schema && effort == "max" {
                "xhigh"
            } else {
                effort
            };
            // A model's explicit `none` capability also opts into disabling thinking on the wire.
            if effort == "none"
                && self.reasoning_effort_support != Some(true)
                && !self.configured_reasoning_efforts().is_some_and(|efforts| {
                    efforts
                        .iter()
                        .any(|value| value.eq_ignore_ascii_case("none"))
                })
            {
                return false;
            }
            request["reasoning_effort"] = serde_json::json!(effort);
        } else if Self::profile_supports_unified_reasoning(
            self.profile_id.as_deref(),
            self.send_openrouter_headers,
        ) {
            let effort = if effort == "max" { "xhigh" } else { effort };
            request["reasoning"] = serde_json::json!({"effort": effort});
        } else {
            return false;
        }
        true
    }

    fn profile_supports_reasoning_effort(profile_id: Option<&str>) -> bool {
        matches!(profile_id, Some(id) if id.eq_ignore_ascii_case("deepseek"))
    }

    pub(super) fn profile_supports_openai_reasoning_effort(profile_id: Option<&str>) -> bool {
        matches!(profile_id, Some(id) if id.eq_ignore_ascii_case("zai") || id.eq_ignore_ascii_case("vsllm"))
    }

    /// DeepSeek-family models accept the DeepSeek-style top-level
    /// `reasoning_effort` request field regardless of which OpenAI-compatible
    /// gateway serves them (issue #352: profiles like opencode-go serve
    /// DeepSeek V4 but were rejected by the profile-id-only check).
    pub(super) fn model_is_deepseek_family(model: &str) -> bool {
        model.trim().to_ascii_lowercase().contains("deepseek")
    }

    /// Does this runtime accept the DeepSeek-style `reasoning_effort` field?
    /// Priority: explicit named-profile config override, then the dedicated
    /// deepseek profile, then the active model family for direct compat
    /// endpoints (never for real OpenRouter, which uses unified reasoning).
    pub(crate) fn supports_deepseek_reasoning_effort(&self) -> bool {
        if self.configured_reasoning_efforts().is_some() {
            return false;
        }
        if self.model_reasoning_support() == Some(false) {
            return false;
        }
        if let Some(explicit) = self.reasoning_effort_support {
            return explicit;
        }
        if Self::profile_supports_reasoning_effort(self.profile_id.as_deref()) {
            return true;
        }
        !self.disable_reasoning_heuristics
            && !Self::profile_supports_unified_reasoning(
                self.profile_id.as_deref(),
                self.send_openrouter_headers,
            )
            && Self::model_is_deepseek_family(&self.model_snapshot())
    }

    /// GPT-family reasoning models (gpt-5.x, codex variants, o-series) accept
    /// the standard OpenAI `reasoning_effort` request field on any
    /// OpenAI-compatible gateway that proxies them (e.g. OpenCode Zen serving
    /// `gpt-5.3-codex-spark`). Real OpenRouter uses unified reasoning instead.
    pub(super) fn model_is_openai_reasoning_family(model: &str) -> bool {
        let model = model.trim().to_ascii_lowercase();
        model.starts_with("gpt-5")
            || model == "gpt-6.1-sol"
            || model.contains("codex")
            || model.starts_with("o1")
            || model.starts_with("o3")
            || model.starts_with("o4")
            || model.starts_with("o5")
    }

    /// Does this runtime accept the OpenAI-style `reasoning_effort` field for
    /// the active model? Only for direct compat endpoints serving GPT-family
    /// reasoning models, and only when no explicit config override or
    /// DeepSeek-style support already applies.
    pub(crate) fn supports_openai_reasoning_effort(&self) -> bool {
        if self.configured_reasoning_efforts().is_some() {
            return true;
        }
        if let Some(explicit) = self.model_reasoning_support() {
            return explicit;
        }
        if self.reasoning_effort_support == Some(false) {
            return false;
        }
        if self.builtin_azure
            || Self::profile_supports_openai_reasoning_effort(self.profile_id.as_deref())
        {
            return true;
        }
        !self.disable_reasoning_heuristics
            && !Self::profile_supports_unified_reasoning(
                self.profile_id.as_deref(),
                self.send_openrouter_headers,
            )
            && Self::model_is_openai_reasoning_family(&self.model_snapshot())
    }

    pub(super) fn model_snapshot(&self) -> String {
        self.model
            .try_read()
            .map_or_else(|_| String::new(), |model| model.clone())
    }

    pub(super) fn model_reasoning_config(
        &self,
    ) -> Option<&(Option<bool>, Option<String>, Vec<String>)> {
        let model = self.model_snapshot().trim().to_ascii_lowercase();
        self.static_reasoning_config.get(&model)
    }

    fn model_reasoning_support(&self) -> Option<bool> {
        self.model_reasoning_config().and_then(|config| config.0)
    }

    fn configured_reasoning_efforts(&self) -> Option<Vec<String>> {
        self.model_reasoning_config()
            .map(|config| config.2.clone())
            .filter(|efforts| !efforts.is_empty())
    }

    pub(super) fn configured_effort_for_model(&self) -> Option<String> {
        self.model_reasoning_config()
            .and_then(|config| config.1.clone())
            .or_else(|| {
                if self.builtin_azure {
                    jcode_base::auth::azure::load_reasoning_effort()
                } else {
                    jcode_base::config::config()
                        .provider
                        .openai_reasoning_effort
                        .clone()
                }
            })
            .and_then(|effort| self.normalize_reasoning_effort_for_self(&effort))
            .filter(|effort| self.selectable_efforts().contains(&effort.as_str()))
    }

    pub(crate) fn supports_any_reasoning_effort(&self) -> bool {
        self.supports_deepseek_reasoning_effort()
            || self.supports_openai_reasoning_effort()
            || Self::profile_supports_unified_reasoning(
                self.profile_id.as_deref(),
                self.send_openrouter_headers,
            )
    }

    pub(crate) fn normalize_reasoning_effort_for_self(&self, effort: &str) -> Option<String> {
        if self.supports_deepseek_reasoning_effort() {
            Self::normalize_reasoning_effort(effort)
        } else if self.supports_openai_reasoning_effort() {
            Self::normalize_openai_reasoning_effort(effort)
        } else {
            Self::normalize_unified_reasoning_effort(effort)
        }
    }

    /// Initial reasoning effort at construction. Named/compat profiles that
    /// support effort honor the user's configured `openai_reasoning_effort`
    /// (issue #352: previously hardcoded to None so the config was ignored).
    pub(super) fn initial_reasoning_effort(
        reasoning_effort_support: Option<bool>,
        profile_id: Option<&str>,
    ) -> Option<String> {
        let supported = reasoning_effort_support.unwrap_or(
            Self::profile_supports_reasoning_effort(profile_id)
                || Self::profile_supports_openai_reasoning_effort(profile_id),
        );
        if !supported {
            return None;
        }
        jcode_base::config::config()
            .provider
            .openai_reasoning_effort
            .as_deref()
            .and_then(|effort| {
                if Self::profile_supports_openai_reasoning_effort(profile_id) {
                    Self::normalize_openai_reasoning_effort(effort)
                } else {
                    Self::normalize_reasoning_effort(effort)
                }
            })
    }

    fn profile_supports_unified_reasoning(
        profile_id: Option<&str>,
        send_openrouter_headers: bool,
    ) -> bool {
        // Real OpenRouter uses unified reasoning. The runtime may carry either
        // no profile id or the "openrouter" doctor-profile id (assigned when
        // the default api base matches the OpenRouter OpenAI-compat profile),
        // so both must qualify (issue: effort rejected on plain OpenRouter).
        (send_openrouter_headers
            && profile_id.is_none_or(|id| id.eq_ignore_ascii_case("openrouter")))
            || profile_id.is_some_and(|id| id.eq_ignore_ascii_case("conifer"))
    }

    fn normalize_reasoning_effort(raw: &str) -> Option<String> {
        let value = raw.trim().to_ascii_lowercase();
        if value.is_empty() {
            return None;
        }
        match value.as_str() {
            "none" | "low" | "medium" | "high" | "max" | "swarm" => Some(value),
            // Match the existing OpenAI UX: accept unknown non-empty effort values
            // by snapping to the strongest setting instead of rejecting the command.
            other => {
                jcode_base::logging::info(&format!(
                    "Warning: Ignoring unsupported DeepSeek reasoning effort '{}'; expected none|low|medium|high|max.",
                    other
                ));
                None
            }
        }
    }

    pub(super) fn normalize_openai_reasoning_effort(raw: &str) -> Option<String> {
        let value = raw.trim().to_ascii_lowercase();
        if value.is_empty() {
            return None;
        }
        match value.as_str() {
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "swarm" => {
                Some(value)
            }
            other => {
                jcode_base::logging::info(&format!(
                    "Warning: Ignoring unsupported OpenAI-compatible reasoning effort '{}'.",
                    other
                ));
                None
            }
        }
    }

    fn normalize_unified_reasoning_effort(raw: &str) -> Option<String> {
        let value = raw.trim().to_ascii_lowercase();
        if value.is_empty() {
            return None;
        }
        match value.as_str() {
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "swarm" => Some(value),
            "max" => Some("xhigh".to_string()),
            other => {
                jcode_base::logging::info(&format!(
                    "Warning: Ignoring unsupported OpenRouter reasoning effort '{}'; expected none|minimal|low|medium|high|xhigh|max alias.",
                    other
                ));
                None
            }
        }
    }

    pub(super) fn current_reasoning_effort(&self) -> Option<String> {
        if !self.supports_any_reasoning_effort() {
            return None;
        }
        match self.reasoning_effort.try_read() {
            Ok(effort) => effort.clone(),
            Err(_) => None,
        }
    }

    pub(super) fn selectable_efforts(&self) -> Vec<&'static str> {
        if let Some(configured) = self.configured_reasoning_efforts() {
            let mut efforts: Vec<&'static str> = configured
                .iter()
                .filter_map(|effort| jcode_provider_core::canonical_reasoning_effort(effort))
                .collect();
            jcode_provider_core::sort_reasoning_efforts(&mut efforts);
            efforts.dedup();
            efforts.push("swarm");
            return efforts;
        }
        if self.supports_deepseek_reasoning_effort() {
            jcode_provider_core::DEEPSEEK_SELECTABLE_EFFORTS.to_vec()
        } else if self.supports_openai_reasoning_effort() {
            jcode_provider_core::OPENAI_SELECTABLE_EFFORTS.to_vec()
        } else if Self::profile_supports_unified_reasoning(
            self.profile_id.as_deref(),
            self.send_openrouter_headers,
        ) {
            jcode_provider_core::OPENROUTER_SELECTABLE_EFFORTS.to_vec()
        } else {
            vec![]
        }
    }
}
