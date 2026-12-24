// Purpose: Represent Copilot premium request policy, session credential preference and the resolved billing identity.
// Invariants: Auto is a preference only. Serialized billing identity distinguishes OAuth subscription use from API key billing.
// Outbound module/file tree:
// crates/jcode-provider-core/src/credentials.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-base/src/mobile_runner_local_tests/session_context.rs
// ├── crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-protocol/src/wire/events/session_events.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/auth_mode/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/provider/runtime.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/receipt_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/credential_breaker.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/token_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_offers.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_dev.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_widget_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome_tests.rs
// └── crates/jcode-tui/src/tui/session_picker/preview_telemetry_tests.rs
use serde::{Deserialize, Serialize};

/// The credential a dual-auth provider will actually use
/// for the next request. This is the authoritative billing identity: `Oauth`
/// means subscription usage, `ApiKey` means cost-based usage. It is resolved
/// once, server-side, from the provider's live credential mode and shipped to
/// remote clients so they never have to re-derive it from a provider name.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedCredential {
    /// OAuth / subscription login (Claude subscription, Codex login, ...).
    Oauth,
    /// Direct provider API key (cost-based billing).
    ApiKey,
}

impl ResolvedCredential {
    pub fn gemini_api_method(self) -> &'static str {
        match self {
            Self::ApiKey => "gemini-api-key",
            Self::Oauth => "code-assist-oauth",
        }
    }

    /// Human-readable label used by header/auth surfaces.
    pub fn auth_method_label(self) -> &'static str {
        match self {
            Self::Oauth => "OAuth",
            Self::ApiKey => "API key",
        }
    }

    /// True when requests bill against a subscription (OAuth) rather than a
    /// metered API key.
    pub fn is_subscription(self) -> bool {
        matches!(self, Self::Oauth)
    }
}

/// Premium request conservation mode for Copilot-compatible providers.
/// 0 = normal (every user message is premium)
/// 1 = one premium per session (first user message only, rest are agent)
/// 2 = zero premium (all requests sent as agent)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PremiumMode {
    Normal = 0,
    OnePerSession = 1,
    Zero = 2,
}

/// Explicit OAuth-vs-API-key credential pin for dual-auth providers
/// (Anthropic and OpenAI). `Auto` means "prefer OAuth when present, fall back
/// to an API key"; the explicit variants pin one route for the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CredentialMode {
    #[default]
    Auto,
    OAuth,
    ApiKey,
}
