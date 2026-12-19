// Purpose: Resolve the active credential and retrieve installed provider runtimes for dispatch.
// Invariants: The OpenRouter execution slot prefers the active compatible profile. A missing slot gets an auth refresh before the availability recheck.
// Outbound module/file tree:
// crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/registry.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/catalog_refresh.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/openrouter.rs
// ├── crates/jcode-base/src/provider/catalog_routes_claude_code.rs
// ├── crates/jcode-base/src/provider/compaction.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/conversation_lifecycle.rs
// ├── crates/jcode-base/src/provider/credit_failover.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/runtime_catalog.rs
// ├── crates/jcode-base/src/provider/runtime_features.rs
// ├── crates/jcode-base/src/provider/runtime_identity.rs
// ├── crates/jcode-base/src/provider/runtime_options.rs
// ├── crates/jcode-base/src/provider/runtime_switch.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/provider/tests/auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/compatible_identity.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/failover_cases_1_tests.rs
// ├── crates/jcode-base/src/provider/tests/fallback_failover.rs
// ├── crates/jcode-base/src/provider/tests/issue_534_profile_preservation.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution_additional_tests.rs
// ├── crates/jcode-base/src/provider/tests/openai_credentials.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/provider/tests/pool_targets.rs
// ├── crates/jcode-base/src/provider/tests/profile_catalog.rs
// ├── crates/jcode-base/src/provider/tests/route_transitions.rs
// ├── crates/jcode-base/src/provider/tests/saved_account_selection.rs
// └── crates/jcode-tui/src/tui/app/turn.rs

use super::*;

impl MultiProvider {
    pub(super) fn resolved_active_credential(
        &self,
    ) -> Option<jcode_provider_core::ResolvedCredential> {
        use jcode_provider_core::ResolvedCredential;
        match self.active_provider() {
            ActiveProvider::Claude => {
                let anthropic = self.anthropic_provider()?;
                Some(match anthropic.credential_mode() {
                    anthropic::AnthropicCredentialMode::OAuth => ResolvedCredential::Oauth,
                    anthropic::AnthropicCredentialMode::ApiKey => ResolvedCredential::ApiKey,
                    // Auto prefers OAuth (Claude subscription) when available,
                    // otherwise falls back to the API key. Mirror that exactly.
                    anthropic::AnthropicCredentialMode::Auto => {
                        if crate::auth::claude::load_credentials().is_ok() {
                            ResolvedCredential::Oauth
                        } else {
                            ResolvedCredential::ApiKey
                        }
                    }
                })
            }
            ActiveProvider::OpenAI => {
                let openai = self.openai_provider()?;
                Some(match openai.credential_mode() {
                    openai::OpenAICredentialMode::OAuth => ResolvedCredential::Oauth,
                    openai::OpenAICredentialMode::ApiKey => ResolvedCredential::ApiKey,
                    // Auto resolves to OAuth first when available, otherwise API key.
                    openai::OpenAICredentialMode::Auto => {
                        if crate::auth::codex::load_oauth_credentials().is_ok() {
                            ResolvedCredential::Oauth
                        } else {
                            ResolvedCredential::ApiKey
                        }
                    }
                })
            }
            ActiveProvider::Gemini => self.gemini_provider()?.active_resolved_credential(),
            _ => None,
        }
    }

    pub(super) fn anthropic_provider(&self) -> Option<Arc<dyn Provider>> {
        self.anthropic
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn openai_provider(&self) -> Option<Arc<dyn Provider>> {
        self.openai
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Runtime that owns stored accounts of `kind`.
    pub(super) fn account_runtime(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<Arc<dyn Provider>> {
        match kind {
            jcode_provider_core::AccountProviderKind::Claude => self.anthropic_provider(),
            jcode_provider_core::AccountProviderKind::OpenAi => self.openai_provider(),
            jcode_provider_core::AccountProviderKind::ClaudeCode => self.claude_code_provider(),
        }
    }

    pub(super) fn antigravity_provider(&self) -> Option<Arc<dyn Provider>> {
        self.antigravity
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn gemini_provider(&self) -> Option<Arc<dyn Provider>> {
        self.gemini
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn copilot_provider(&self) -> Option<Arc<dyn Provider>> {
        self.copilot_api
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn cursor_provider(&self) -> Option<Arc<dyn Provider>> {
        self.cursor
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn claude_code_provider(&self) -> Option<Arc<dyn Provider>> {
        self.claude_code
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn bedrock_provider(&self) -> Option<Arc<bedrock::BedrockProvider>> {
        self.bedrock
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn openrouter_provider(&self) -> Option<Arc<dyn Provider>> {
        ProviderRegistry::new(self).real_openrouter()
    }

    pub(super) fn active_openrouter_execution_provider(&self) -> Option<Arc<dyn Provider>> {
        ProviderRegistry::new(self).active_openrouter_execution()
    }

    pub(super) fn active_runtime_provider(&self) -> Option<Arc<dyn Provider>> {
        match self.active_provider() {
            ActiveProvider::Claude => self.anthropic_provider(),
            ActiveProvider::OpenAI => self.openai_provider(),
            ActiveProvider::Copilot => self.copilot_provider(),
            ActiveProvider::Antigravity => self.antigravity_provider(),
            ActiveProvider::Gemini => self.gemini_provider(),
            ActiveProvider::Cursor => self.cursor_provider(),
            ActiveProvider::ClaudeCode => self.claude_code_provider(),
            ActiveProvider::Bedrock => self
                .bedrock_provider()
                .map(|provider| provider as Arc<dyn Provider>),
            ActiveProvider::OpenRouter => self.active_openrouter_execution_provider(),
        }
    }

    pub(super) fn clear_active_openai_compatible_profile(&self) {
        ProviderRegistry::new(self).clear_active_compatible_profile();
    }

    pub(super) fn has_claude_runtime(&self) -> bool {
        self.anthropic_provider().is_some()
    }

    pub(super) fn provider_slot_available(&self, provider: ActiveProvider) -> bool {
        match provider {
            ActiveProvider::Claude => self.has_claude_runtime(),
            ActiveProvider::OpenAI => self.openai_provider().is_some(),
            ActiveProvider::Copilot => self.copilot_provider().is_some(),
            ActiveProvider::Antigravity => self.antigravity_provider().is_some(),
            ActiveProvider::Gemini => self.gemini_provider().is_some(),
            ActiveProvider::Cursor => self.cursor_provider().is_some(),
            ActiveProvider::ClaudeCode => self.claude_code_provider().is_some(),
            ActiveProvider::Bedrock => self.bedrock_provider().is_some(),
            // The OpenRouter slot executes through the *active* runtime: a
            // direct OpenAI-compatible profile when one is active, else real
            // OpenRouter. Checking only the real slot here made dispatch treat
            // an active compat profile (e.g. minimax) as "not configured"
            // whenever no OPENROUTER_API_KEY existed, and the failover loop
            // then silently rerouted the request to another provider such as
            // OpenAI (issue #358).
            ActiveProvider::OpenRouter => self.active_openrouter_execution_provider().is_some(),
        }
    }

    pub(super) fn reconcile_auth_if_provider_missing(&self, provider: ActiveProvider) -> bool {
        if self.provider_slot_available(provider) {
            return true;
        }

        crate::logging::info(&format!(
            "Provider {} missing at use site; reconciling auth from disk",
            Self::provider_label(provider)
        ));
        Provider::on_auth_changed(self);
        self.provider_slot_available(provider)
    }
}

/// Whether reasoning deltas should be persisted in session history for later
/// provider context reconstruction.
///
/// Display is controlled separately by `display.show_thinking`. Persist only
/// when a provider request builder can safely send the stored block back in
/// the provider-native shape. Anthropic is included only because we preserve
/// its thinking signatures in `ContentBlock::AnthropicThinking`.
pub fn stores_reasoning_content_for_context(provider_name: &str) -> bool {
    if !crate::config::config().provider.preserve_reasoning_context {
        return false;
    }
    matches!(
        provider_name.to_ascii_lowercase().as_str(),
        "openrouter" | "anthropic" | "claude" | "openai"
    )
}
