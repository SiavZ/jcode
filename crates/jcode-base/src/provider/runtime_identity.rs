// Purpose: Resolve runtime names, current models, pinned accounts and explicit credential settings.
// Invariants: Preserve profile display identity and distinguish explicit billing choice from automatic selection.
// Outbound module/file tree:
// crates/jcode-base/src/provider/runtime_identity.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/runtime_identity.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// └── crates/jcode-base/src/provider/request.rs
use super::*;

impl MultiProvider {
    pub(super) fn runtime_name(&self) -> &str {
        match self.active_provider() {
            ActiveProvider::Claude => "Claude",
            ActiveProvider::OpenAI => "OpenAI",
            ActiveProvider::Copilot => "Copilot",
            ActiveProvider::Antigravity => "Antigravity",
            ActiveProvider::Gemini => "Gemini",
            ActiveProvider::Cursor => "Cursor",
            ActiveProvider::ClaudeCode => "Claude Code",
            ActiveProvider::Bedrock => "Bedrock",
            ActiveProvider::OpenRouter => "OpenRouter",
        }
    }

    pub(super) fn selected_display_name(&self) -> String {
        // The OpenRouter slot multiplexes the public aggregator and every
        // direct OpenAI-compatible profile (NVIDIA NIM, DeepSeek, ...). Ask the
        // active execution runtime for its own label so the UI reflects the
        // profile selected at runtime rather than the fixed "OpenRouter" name.
        if matches!(self.active_provider(), ActiveProvider::OpenRouter)
            && let Some(execution) = self.active_openrouter_execution_provider()
        {
            return execution.runtime_display_name();
        }
        self.name().to_string()
    }

    pub(super) fn runtime_model(&self) -> String {
        match self.active_provider() {
            ActiveProvider::Claude => {
                // Prefer anthropic if available
                if let Some(anthropic) = self.anthropic_provider() {
                    anthropic.model()
                } else {
                    jcode_provider_core::DEFAULT_CLAUDE_MODEL.to_string()
                }
            }
            ActiveProvider::OpenAI => self
                .openai_provider()
                .map(|o| o.model())
                .unwrap_or_else(|| jcode_provider_core::DEFAULT_OPENAI_MODEL.to_string()),
            ActiveProvider::Copilot => self
                .copilot_provider()
                .map(|o| o.model())
                .unwrap_or_else(|| "claude-sonnet-4".to_string()),
            ActiveProvider::Antigravity => self
                .antigravity_provider()
                .map(|o| o.model())
                .unwrap_or_else(|| "default".to_string()),
            ActiveProvider::Gemini => self
                .gemini_provider()
                .map(|o| o.model())
                .unwrap_or_else(|| "gemini-2.5-pro".to_string()),
            ActiveProvider::Cursor => self
                .cursor_provider()
                .map(|o| o.model())
                .unwrap_or_else(|| "composer-2.5".to_string()),
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .map(|o| o.model())
                .unwrap_or_else(|| jcode_provider_core::DEFAULT_CLAUDE_MODEL.to_string()),
            ActiveProvider::Bedrock => self
                .bedrock_provider()
                .map(|o| o.model())
                .unwrap_or_else(|| "anthropic.claude-3-5-sonnet-20241022-v2:0".to_string()),
            ActiveProvider::OpenRouter => self
                .active_openrouter_execution_provider()
                .map(|o| o.model())
                .unwrap_or_else(|| "anthropic/claude-sonnet-4".to_string()),
        }
    }

    pub(super) fn runtime_set_account_pin(
        &self,
        kind: AccountProviderKind,
        pin: Option<AccountPin>,
    ) -> Result<()> {
        if let Some(cli) = self.claude_pin_via_cli(kind, &pin) {
            return cli;
        }
        match self.account_runtime(kind) {
            Some(provider) => provider.set_account_pin(kind, pin),
            None if pin.is_none() => Ok(()),
            None => Err(anyhow!(
                "{} provider is not configured",
                match kind {
                    AccountProviderKind::Claude => "Anthropic",
                    AccountProviderKind::OpenAi => "OpenAI",
                    AccountProviderKind::ClaudeCode => "Claude Code",
                }
            )),
        }
    }

    pub(super) fn runtime_credential_mode(&self) -> CredentialMode {
        let active = self.active_provider();
        match active {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .map(|provider| provider.credential_mode())
                .unwrap_or(CredentialMode::Auto),
            ActiveProvider::OpenAI => self
                .openai_provider()
                .map(|provider| provider.credential_mode())
                .unwrap_or(CredentialMode::Auto),
            _ => CredentialMode::Auto,
        }
    }

    pub(super) fn runtime_set_credential_mode(&self, mode: CredentialMode) -> Result<()> {
        let active = self.active_provider();
        match active {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .ok_or_else(|| anyhow!("Anthropic provider is not configured"))?
                .set_credential_mode(mode)?,
            ActiveProvider::OpenAI => self
                .openai_provider()
                .ok_or_else(|| anyhow!("OpenAI provider is not configured"))?
                .set_credential_mode(mode)?,
            _ if mode == CredentialMode::Auto => return Ok(()),
            _ => anyhow::bail!(
                "Provider {} does not support OAuth/API-key credential selection",
                Self::provider_label(active)
            ),
        }
        self.set_active_provider(active);
        Ok(())
    }

    pub(super) fn runtime_serving_oauth_account_label(&self) -> Option<String> {
        match self.active_provider() {
            ActiveProvider::OpenAI => self
                .openai_provider()
                .and_then(|runtime| runtime.serving_oauth_account_label()),
            ActiveProvider::Claude => self
                .anthropic_provider()
                .and_then(|runtime| runtime.serving_oauth_account_label()),
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .and_then(|runtime| runtime.serving_oauth_account_label()),
            _ => None,
        }
    }

    pub(super) fn runtime_active_oauth_account_email(&self) -> Option<String> {
        let runtime = match self.active_provider() {
            ActiveProvider::Claude => self.anthropic_provider(),
            ActiveProvider::OpenAI => self.openai_provider(),
            ActiveProvider::Copilot => self.copilot_provider(),
            ActiveProvider::Antigravity => self.antigravity_provider(),
            ActiveProvider::Gemini => self.gemini_provider(),
            ActiveProvider::Cursor => self.cursor_provider(),
            ActiveProvider::ClaudeCode => self.claude_code_provider(),
            ActiveProvider::Bedrock => self.bedrock_provider().map(|p| p as Arc<dyn Provider>),
            ActiveProvider::OpenRouter => self.active_openrouter_execution_provider(),
        }?;
        runtime.active_oauth_account_email()
    }

    pub(super) fn runtime_set_oauth_account(&self, label: Option<&str>) -> Result<()> {
        let active = self.active_provider();
        if let Some(label) = label {
            let method = match active {
                ActiveProvider::Claude | ActiveProvider::ClaudeCode => "claude-oauth",
                ActiveProvider::OpenAI => "openai-oauth",
                _ => anyhow::bail!("This provider does not support saved OAuth accounts"),
            };
            return self.set_model_on_saved_account(method, label, &self.model());
        }
        let runtime = match active {
            ActiveProvider::Claude => self.anthropic_provider(),
            ActiveProvider::OpenAI => self.openai_provider(),
            _ => None,
        };
        if let Some(runtime) = runtime {
            runtime.set_oauth_account(None)?;
        }
        self.invalidate_routes_memo();
        Ok(())
    }

    pub(super) fn runtime_active_explicit_credential(
        &self,
    ) -> Option<jcode_provider_core::ResolvedCredential> {
        use jcode_provider_core::ResolvedCredential;
        // Only report an *explicit* in-memory pin. Auto mode returns `None` so
        // callers fall back to their cheaper cached heuristic without forcing
        // a disk read on every frame. This stays in lockstep with
        // `active_resolved_credential`'s explicit arms above.
        match self.active_provider() {
            ActiveProvider::Claude => match self.anthropic_provider()?.credential_mode() {
                anthropic::AnthropicCredentialMode::OAuth => Some(ResolvedCredential::Oauth),
                anthropic::AnthropicCredentialMode::ApiKey => Some(ResolvedCredential::ApiKey),
                anthropic::AnthropicCredentialMode::Auto => None,
            },
            ActiveProvider::OpenAI => match self.openai_provider()?.credential_mode() {
                openai::OpenAICredentialMode::OAuth => Some(ResolvedCredential::Oauth),
                openai::OpenAICredentialMode::ApiKey => Some(ResolvedCredential::ApiKey),
                openai::OpenAICredentialMode::Auto => None,
            },
            _ => None,
        }
    }
}
