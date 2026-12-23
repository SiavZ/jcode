// Purpose: Map provider keys and concrete login targets to authentication states and emit status snapshots.
// Invariants: Report OAuth and API key availability independently and log only state labels and flags alongside the caller surface.
// Outbound module/file tree:
// crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// └── crates/jcode-base/src/subscription_catalog.rs
// Inbound consuming file tree:
// crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// └── crates/jcode-base/src/auth/status_detail.rs
use super::{AuthState, AuthStatus};
use crate::provider_catalog::LoginProviderAuthStateKey;
use crate::provider_catalog::LoginProviderDescriptor;

impl AuthStatus {
    /// Returns true if at least one provider has usable credentials.
    pub fn has_any_available(&self) -> bool {
        self.anthropic.state == AuthState::Available
            || self.jcode == AuthState::Available
            || self.openai == AuthState::Available
            || self.openrouter == AuthState::Available
            || self.azure == AuthState::Available
            || self.bedrock == AuthState::Available
            || self.copilot == AuthState::Available
            || self.antigravity == AuthState::Available
            || self.gemini == AuthState::Available
            || self.cursor == AuthState::Available
            || self.grok_build == AuthState::Available
            || self.claude_code == AuthState::Available
            || self.openai_compatible_any == AuthState::Available
    }

    /// Emit a structured, non-secret snapshot of which providers currently have
    /// credentials configured. This is the single best line to ask a user to
    /// share when debugging "my model picker is empty / only OpenAI+Anthropic
    /// show / login silently failed" reports: it records, per provider, whether
    /// jcode believes credentials are available/expired/missing without leaking
    /// any token or key material.
    ///
    /// `surface` describes where the snapshot was taken from (for example
    /// `model_picker`, `auth_changed`, `catalog_refresh`) so logs can be
    /// correlated with the user action that triggered them.
    pub fn log_snapshot(&self, surface: &str) {
        crate::logging::event_info(
            "auth_status_snapshot",
            vec![
                ("surface", surface.to_string()),
                ("any_available", self.has_any_available().to_string()),
                ("jcode", self.jcode.label().to_string()),
                ("anthropic", self.anthropic.state.label().to_string()),
                ("anthropic_oauth", self.anthropic.has_oauth.to_string()),
                ("anthropic_api", self.anthropic.has_api_key.to_string()),
                ("openai", self.openai.label().to_string()),
                ("openai_oauth", self.openai_has_oauth.to_string()),
                ("openai_api", self.openai_has_api_key.to_string()),
                ("openrouter", self.openrouter.label().to_string()),
                ("azure", self.azure.label().to_string()),
                ("azure_api", self.azure_has_api_key.to_string()),
                ("azure_entra", self.azure_uses_entra.to_string()),
                ("bedrock", self.bedrock.label().to_string()),
                ("copilot", self.copilot.label().to_string()),
                ("copilot_cred", self.copilot_has_api_token.to_string()),
                ("antigravity", self.antigravity.label().to_string()),
                ("gemini", self.gemini.label().to_string()),
                ("cursor", self.cursor.label().to_string()),
                ("grok_build", self.grok_build.label().to_string()),
                ("claude_code", self.claude_code.label().to_string()),
            ],
        );
    }

    pub fn has_any_untrusted_external_auth() -> bool {
        crate::auth::codex::has_unconsented_legacy_credentials()
            || crate::auth::claude::has_unconsented_external_auth().is_some()
            || crate::auth::claude::has_unconsented_native_auth()
            || crate::auth::external::has_any_unconsented_external_auth()
            || crate::auth::gemini::has_unconsented_cli_auth()
            || crate::auth::copilot::has_unconsented_external_auth().is_some()
            || crate::auth::cursor::has_unconsented_external_auth().is_some()
    }

    pub fn state_for_key(&self, key: LoginProviderAuthStateKey) -> AuthState {
        match key {
            LoginProviderAuthStateKey::ExternalImport => {
                if Self::has_any_untrusted_external_auth() {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            LoginProviderAuthStateKey::Jcode => self.jcode,
            LoginProviderAuthStateKey::Anthropic => self.anthropic.state,
            LoginProviderAuthStateKey::OpenAi => self.openai,
            LoginProviderAuthStateKey::Azure => self.azure,
            LoginProviderAuthStateKey::Bedrock => self.bedrock,
            LoginProviderAuthStateKey::OpenRouterLike => self.openrouter,
            LoginProviderAuthStateKey::Copilot => self.copilot,
            LoginProviderAuthStateKey::Antigravity => self.antigravity,
            LoginProviderAuthStateKey::Gemini => self.gemini,
            LoginProviderAuthStateKey::Cursor => self.cursor,
            LoginProviderAuthStateKey::GrokBuild => self.grok_build,
            LoginProviderAuthStateKey::ClaudeCode => self.claude_code,
            LoginProviderAuthStateKey::Google => self.google,
        }
    }

    pub fn state_for_provider(&self, provider: LoginProviderDescriptor) -> AuthState {
        match provider.target {
            crate::provider_catalog::LoginProviderTarget::AutoImport => {
                if Self::has_any_untrusted_external_auth() {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            crate::provider_catalog::LoginProviderTarget::Jcode => {
                if crate::subscription_catalog::has_credentials() {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            crate::provider_catalog::LoginProviderTarget::OpenRouter => {
                if api_key_available("OPENROUTER_API_KEY", "openrouter.env") {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            crate::provider_catalog::LoginProviderTarget::OpenAiApiKey => {
                if api_key_available("OPENAI_API_KEY", "openai.env") {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            // The `anthropic-api` login provider is the *API-key* path. It must
            // report on the presence of an Anthropic API key alone, never borrow
            // the OAuth/subscription credential's availability (that is the
            // separate `claude` provider). Sharing `auth_state_key::Anthropic`
            // previously made this provider claim "available / OAuth + API key"
            // even with zero API key configured, which then failed at request
            // time because API-key mode never falls back to OAuth.
            crate::provider_catalog::LoginProviderTarget::ClaudeApiKey => {
                if api_key_available("ANTHROPIC_API_KEY", "anthropic.env") {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            // The `claude` login provider is the *OAuth/subscription* path: the
            // mirror image of the `anthropic-api` rule above. It must report on
            // the OAuth credential alone, never borrow the API key's
            // availability, so the two rows never blur into one ambiguous
            // "OAuth + API key" answer.
            crate::provider_catalog::LoginProviderTarget::Claude => self.anthropic.oauth_state,
            // Same split for OpenAI: `openai` is the ChatGPT/Codex OAuth login,
            // `openai-api` (handled above) is the API-key login.
            crate::provider_catalog::LoginProviderTarget::OpenAi => self.openai_oauth_state,
            crate::provider_catalog::LoginProviderTarget::Bedrock => {
                if crate::provider::bedrock::BedrockProvider::has_credentials() {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            crate::provider_catalog::LoginProviderTarget::GrokBuild => self.grok_build,
            crate::provider_catalog::LoginProviderTarget::ClaudeCode => self.claude_code,
            crate::provider_catalog::LoginProviderTarget::OpenAiCompatible(profile) => {
                if crate::provider_catalog::openai_compatible_profile_is_configured(profile) {
                    AuthState::Available
                } else {
                    AuthState::NotConfigured
                }
            }
            _ => self.state_for_key(provider.auth_state_key),
        }
    }
}

fn api_key_available(env_key: &str, file_name: &str) -> bool {
    crate::provider_catalog::load_api_key_from_env_or_config(env_key, file_name).is_some()
}
