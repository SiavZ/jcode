// Purpose: Represent provider availability, credential flags, validation evidence and health summaries.
// Invariants: Retain independent OAuth states and configuration flags and include refresh history only when present.
// Outbound module/file tree:
// crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-auth-types/src/lib.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/active_method.rs
// ├── crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/doctor.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/google/tests.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking/defaults.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/provider_keys_1_tests.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/status_cache_tests.rs
// ├── crates/jcode-base/src/auth/status_detail.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/auth/tests/commands_and_cache.rs
// ├── crates/jcode-base/src/auth/tests/login_sources.rs
// ├── crates/jcode-base/src/auth/tests/provider_status.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth/render_markdown_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/azure.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/header_tests/model_and_auth.rs
// ├── crates/jcode-tui/src/tui/ui_header/persistent.rs
// ├── crates/jcode-tui/src/tui/ui_header/provider_label.rs
// ├── crates/jcode-tui/src/tui/ui_header/secondary.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/release_screenshots.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
pub use jcode_auth_types::{
    AuthCredentialSource, AuthExpiryConfidence, AuthReadinessLevel, AuthRefreshSupport, AuthState,
    AuthValidationMethod,
};

use serde::{Deserialize, Serialize};

/// Cached low-level authentication snapshot for all supported providers.
///
/// This is the probe/cache substrate. New CLI and UI surfaces should prefer
/// `AuthStatus::assessment_for_provider`, which normalizes these raw fields into
/// the canonical provider auth contract (`ProviderAuthAssessment`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuthStatus {
    /// Jcode subscription router credentials
    pub jcode: AuthState,
    /// Anthropic provider (Claude models) - via OAuth or API key
    pub anthropic: ProviderAuth,
    /// OpenRouter provider - via API key
    pub openrouter: AuthState,
    /// Azure OpenAI provider - via Entra ID or API key
    pub azure: AuthState,
    /// AWS Bedrock provider - via Bedrock API key or AWS credentials
    pub bedrock: AuthState,
    /// OpenAI provider - via OAuth or API key
    pub openai: AuthState,
    /// OpenAI has OAuth credentials
    pub openai_has_oauth: bool,
    /// OpenAI OAuth credential state alone (ignores any API key). Lets the
    /// OAuth/subscription login surface report honestly instead of borrowing
    /// the API key's availability.
    pub openai_oauth_state: AuthState,
    /// OpenAI has API key available
    pub openai_has_api_key: bool,
    /// Azure OpenAI has API key available
    pub azure_has_api_key: bool,
    /// Azure OpenAI is configured for Entra ID authentication
    pub azure_uses_entra: bool,
    /// Copilot API available (GitHub OAuth token found)
    pub copilot: AuthState,
    /// Copilot has API token (from hosts.json/apps.json/GITHUB_TOKEN)
    pub copilot_has_api_token: bool,
    /// Antigravity OAuth configured
    pub antigravity: AuthState,
    /// Native Gemini credential availability and selected transport.
    pub gemini: AuthState,
    #[serde(default)]
    pub gemini_credential: Option<jcode_provider_core::ResolvedCredential>,
    /// Process-local route bit for cache-only readers. Never re-read a key to
    /// distinguish an API-key login from Code Assist OAuth during presence.
    #[serde(skip)]
    pub gemini_uses_api_key: bool,
    /// Cursor provider configured via Cursor Agent plus API key or CLI session
    pub cursor: AuthState,
    /// Grok Build CLI is installed. Runtime auth is delegated to its cached login.
    pub grok_build: AuthState,
    /// Claude Code CLI binary is installed. The CLI owns its login; jcode
    /// never reads those credentials.
    #[serde(default)]
    pub claude_code: AuthState,
    /// Any OpenAI-compatible catalog profile (Cerebras, Groq, ...) has usable
    /// credentials. These have no dedicated field and, since e0796a51c, no
    /// longer count toward the native `openrouter` slot.
    #[serde(default)]
    pub openai_compatible_any: AuthState,
    /// Google/Gmail OAuth configured
    pub google: AuthState,
    /// Google Gmail has send capability (Full tier)
    pub google_can_send: bool,
}

/// Auth state for Anthropic which has multiple auth methods
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct ProviderAuth {
    /// Overall state (best of available methods)
    pub state: AuthState,
    /// Has OAuth credentials
    pub has_oauth: bool,
    /// OAuth credential state alone (ignores any API key). Lets the
    /// OAuth/subscription login surface report honestly instead of borrowing
    /// the API key's availability.
    pub oauth_state: AuthState,
    /// Has API key
    pub has_api_key: bool,
}

/// Canonical auth contract for one login provider.
///
/// This is the single structured answer that UI, CLI reports, diagnostics, and
/// provider setup should consume when they need to explain or act on auth state.
/// It combines the cached credential probe, source attribution, refresh metadata,
/// and runtime validation records into one provider-scoped assessment.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderAuthAssessment {
    pub state: AuthState,
    pub readiness: AuthReadinessLevel,
    pub method_detail: String,
    pub credential_source: AuthCredentialSource,
    pub credential_source_detail: String,
    pub expiry_confidence: AuthExpiryConfidence,
    pub refresh_support: AuthRefreshSupport,
    pub validation_method: AuthValidationMethod,
    pub last_validation: Option<jcode_auth_types::ProviderValidationRecord>,
    pub last_refresh: Option<crate::auth::refresh_state::ProviderRefreshRecord>,
}

impl ProviderAuthAssessment {
    pub fn is_available(&self) -> bool {
        self.state == AuthState::Available
    }

    pub fn is_configured(&self) -> bool {
        self.state != AuthState::NotConfigured
    }

    pub fn health_summary(&self) -> String {
        let mut parts = vec![
            format!("readiness: {}", self.readiness.label()),
            format!("source: {}", self.credential_source_detail),
            format!("expiry: {}", self.expiry_confidence.label()),
            format!("refresh: {}", self.refresh_support.label()),
            format!("probe: {}", self.validation_method.label()),
        ];

        if let Some(record) = self.last_refresh.as_ref() {
            parts.push(format!(
                "last refresh: {}",
                crate::auth::refresh_state::format_record_label(record)
            ));
        }

        parts.join(" · ")
    }
}
