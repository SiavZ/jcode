// Purpose: Parse Anthropic and OpenAI aliases and translate explicit credential pins across session, model and CLI vocabularies.
// Invariants: An explicit mode applies only to its own provider. An automatic mode produces no pinned route.
// Outbound module/file tree:
// crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/auth_mode/tests.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// └── crates/jcode-provider-core/src/selection/identity.rs
// Inbound consuming file tree:
// crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-provider-core/src/auth_mode/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-core/src/route_tests.rs
// ├── crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// └── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
//! Canonical source of truth for the OAuth-vs-API-key credential decision of
//! the two "dual-auth" providers: Anthropic/Claude and OpenAI.
//!
//! These providers each support *both* a subscription/OAuth login and a direct
//! API key, so every request needs an explicit "which credential" decision.
//!
//! Historically jcode encoded that decision as free-form strings spread across
//! several overlapping vocabularies:
//!
//! | concept              | runtime env (`JCODE_RUNTIME_PROVIDER`) | route / stable-id    | CLI `--provider` | model prefix     |
//! |----------------------|----------------------------------------|----------------------|------------------|------------------|
//! | Claude, OAuth        | `claude`                               | `claude-oauth`       | `claude`         | `claude-oauth:`  |
//! | Claude, API key      | `claude-api`                           | `anthropic-api-key`  | `anthropic-api`  | `claude-api:`    |
//! | OpenAI, OAuth        | `openai`                               | `openai-oauth`       | `openai`         | `openai-oauth:`  |
//! | OpenAI, API key      | `openai-api`                           | `openai-api-key`     | `openai-api`     | `openai-api:`    |
//!
//! Each call site used to parse its own subset of these aliases by hand, and the
//! subsets drifted: e.g. one parser accepted `openai` but not `openai-oauth`,
//! another accepted `claude`/`anthropic` but silently ignored `claude-oauth`.
//! When a string from one vocabulary leaked into a parser that only knew
//! another, the OAuth and API-key paths got mixed up.
//!
//! This module is the single place that:
//!   * parses *any* alias from *any* vocabulary into a structured
//!     [`AuthRoute`] (`provider` + `mode`), and
//!   * emits the canonical string for each vocabulary.
//!
//! Every credential-mode parser and every UI/billing surface should go through
//! here instead of re-deriving the decision from ad-hoc string matches.

use crate::selection::ActiveProvider;
use crate::{CredentialMode, ResolvedCredential};

impl CredentialMode {
    /// Resolve the runtime-env pin (JCODE_*_AUTH / route aliases) for a
    /// dual-auth provider through the canonical auth_mode vocabulary.
    pub fn from_runtime_env(provider: DualAuthProvider) -> Self {
        match runtime_env_pinned_mode(provider) {
            Some(AuthMode::ApiKey) => Self::ApiKey,
            Some(AuthMode::Oauth) => Self::OAuth,
            None => Self::Auto,
        }
    }

    /// The canonical dual-auth route this explicit mode pins, if any.
    /// `Auto` has no explicit pin and returns `None`.
    pub fn auth_route(self, provider: DualAuthProvider) -> Option<AuthRoute> {
        match (self, provider) {
            (Self::Auto, _) => None,
            (Self::OAuth, DualAuthProvider::Anthropic) => {
                Some(AuthRoute::anthropic(AuthMode::Oauth))
            }
            (Self::ApiKey, DualAuthProvider::Anthropic) => {
                Some(AuthRoute::anthropic(AuthMode::ApiKey))
            }
            (Self::OAuth, DualAuthProvider::OpenAI) => Some(AuthRoute::openai(AuthMode::Oauth)),
            (Self::ApiKey, DualAuthProvider::OpenAI) => Some(AuthRoute::openai(AuthMode::ApiKey)),
        }
    }
}

/// A provider that supports *both* a subscription/OAuth login and a direct
/// API-key credential, and therefore needs an explicit OAuth-vs-API decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DualAuthProvider {
    /// Anthropic / Claude (Claude subscription OAuth vs `ANTHROPIC_API_KEY`).
    Anthropic,
    /// OpenAI (ChatGPT/Codex OAuth vs `OPENAI_API_KEY`).
    OpenAI,
}

impl DualAuthProvider {
    /// The dual-auth provider backing an [`ActiveProvider`], if any. Returns
    /// `None` for providers with no OAuth-vs-API-key ambiguity.
    pub const fn from_active_provider(provider: ActiveProvider) -> Option<Self> {
        match provider {
            ActiveProvider::Claude => Some(Self::Anthropic),
            ActiveProvider::OpenAI => Some(Self::OpenAI),
            _ => None,
        }
    }

    /// The execution slot this credential decision routes through.
    pub const fn active_provider(self) -> ActiveProvider {
        match self {
            Self::Anthropic => ActiveProvider::Claude,
            Self::OpenAI => ActiveProvider::OpenAI,
        }
    }

    /// Model prefix that routes to this provider *without* pinning a
    /// credential, leaving the runtime in automatic mode (prefer OAuth, fall
    /// back to an API key). This is the counterpart to
    /// [`AuthRoute::model_prefix`], which always pins one credential.
    ///
    /// `AuthRoute::parse_explicit_credential_prefix` treats exactly these
    /// prefixes as non-pinning, so the two stay in lockstep.
    pub const fn bare_model_prefix(self) -> &'static str {
        match self {
            Self::Anthropic => "claude",
            Self::OpenAI => "openai",
        }
    }
}

/// Which credential a dual-auth provider will actually use for a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AuthMode {
    /// OAuth / subscription login (Claude subscription, ChatGPT/Codex login).
    Oauth,
    /// Direct provider API key (metered / cost-based billing).
    ApiKey,
}

impl AuthMode {
    /// True when requests bill against a subscription rather than a metered key.
    pub const fn is_subscription(self) -> bool {
        matches!(self, Self::Oauth)
    }

    /// Map to the wire-level [`ResolvedCredential`] billing identity.
    pub const fn resolved_credential(self) -> ResolvedCredential {
        match self {
            Self::Oauth => ResolvedCredential::Oauth,
            Self::ApiKey => ResolvedCredential::ApiKey,
        }
    }
}

impl From<AuthMode> for ResolvedCredential {
    fn from(mode: AuthMode) -> Self {
        mode.resolved_credential()
    }
}

/// A fully resolved dual-auth credential decision: *which provider* and *which
/// credential*. This is the structured value that every vocabulary string maps
/// to and is generated from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AuthRoute {
    pub provider: DualAuthProvider,
    pub mode: AuthMode,
}

impl AuthRoute {
    pub const fn new(provider: DualAuthProvider, mode: AuthMode) -> Self {
        Self { provider, mode }
    }

    pub const fn anthropic(mode: AuthMode) -> Self {
        Self::new(DualAuthProvider::Anthropic, mode)
    }

    pub const fn openai(mode: AuthMode) -> Self {
        Self::new(DualAuthProvider::OpenAI, mode)
    }

    /// Parse a dual-auth token from *any* of jcode's overlapping vocabularies
    /// (runtime env, route stable-id, CLI `--provider`, or bare model prefix).
    ///
    /// Returns `None` for tokens that do not pin a dual-auth credential route,
    /// including bare aliases for non-dual providers (`openrouter`, `copilot`,
    /// ...), unknown strings, and the empty string. A `None` result is what the
    /// providers treat as "auto" (no explicit OAuth-vs-API pin).
    ///
    /// A single trailing `:` is tolerated so callers can pass a model prefix
    /// such as `claude-oauth:` directly. Full prefixed model specs
    /// (`claude-oauth:model`) are *not* parsed here; resolve the prefix with
    /// `explicit_model_provider_prefix` first.
    pub fn parse(token: &str) -> Option<Self> {
        let token = token.trim().strip_suffix(':').unwrap_or(token.trim());
        match token.trim().to_ascii_lowercase().as_str() {
            // Anthropic / Claude -- OAuth / subscription.
            "claude" | "anthropic" | "claude-oauth" | "anthropic-oauth" => {
                Some(Self::anthropic(AuthMode::Oauth))
            }
            // Anthropic / Claude -- direct API key.
            //
            // Bare `api-key` historically resolves to Anthropic in the route
            // vocabulary (see `ModelRouteApiMethod::parse`), so keep that.
            "claude-api" | "anthropic-api" | "anthropic-api-key" | "claude-api-key"
            | "anthropic-key" | "claude-key" | "api-key" => Some(Self::anthropic(AuthMode::ApiKey)),
            // OpenAI -- OAuth / ChatGPT-Codex login.
            "openai" | "openai-oauth" => Some(Self::openai(AuthMode::Oauth)),
            // OpenAI -- direct API key.
            "openai-api" | "openai-api-key" | "openai-key" | "openai-apikey"
            | "openai-platform" | "platform-openai" => Some(Self::openai(AuthMode::ApiKey)),
            _ => None,
        }
    }

    /// The execution slot this route runs through.
    pub const fn active_provider(self) -> ActiveProvider {
        self.provider.active_provider()
    }

    /// The wire-level billing identity for this route.
    pub const fn resolved_credential(self) -> ResolvedCredential {
        self.mode.resolved_credential()
    }

    /// Parse a *model prefix* that explicitly pins a dual-auth credential.
    ///
    /// This differs from [`AuthRoute::parse`] in the bare-provider cases: in the
    /// model-prefix vocabulary `claude:` / `anthropic:` / `openai:` mean "route
    /// to this provider but keep the current credential (auto)", so they do NOT
    /// pin a credential and return `None` here. Only the explicit credential
    /// prefixes (`claude-oauth:`, `claude-api:`, `openai-oauth:`, `openai-api:`,
    /// and their stable-id spellings) pin one.
    ///
    /// A single trailing `:` is tolerated so callers can pass the raw prefix.
    pub fn parse_explicit_credential_prefix(prefix: &str) -> Option<Self> {
        let token = prefix.trim().strip_suffix(':').unwrap_or(prefix.trim());
        match token.trim().to_ascii_lowercase().as_str() {
            // Bare provider aliases do not pin a credential in this vocabulary.
            "claude" | "anthropic" | "openai" => None,
            other => Self::parse(other),
        }
    }

    /// Canonical `JCODE_RUNTIME_PROVIDER` value that pins this route.
    pub const fn runtime_provider_key(self) -> &'static str {
        match (self.provider, self.mode) {
            (DualAuthProvider::Anthropic, AuthMode::Oauth) => "claude",
            (DualAuthProvider::Anthropic, AuthMode::ApiKey) => "claude-api",
            (DualAuthProvider::OpenAI, AuthMode::Oauth) => "openai",
            (DualAuthProvider::OpenAI, AuthMode::ApiKey) => "openai-api",
        }
    }

    /// Canonical route `api_method` / [`crate::RuntimeKey`] stable-id.
    pub const fn route_api_method(self) -> &'static str {
        match (self.provider, self.mode) {
            (DualAuthProvider::Anthropic, AuthMode::Oauth) => "claude-oauth",
            (DualAuthProvider::Anthropic, AuthMode::ApiKey) => "anthropic-api-key",
            (DualAuthProvider::OpenAI, AuthMode::Oauth) => "openai-oauth",
            (DualAuthProvider::OpenAI, AuthMode::ApiKey) => "openai-api-key",
        }
    }

    /// Canonical model-switch prefix (without the trailing colon).
    pub const fn model_prefix(self) -> &'static str {
        match (self.provider, self.mode) {
            (DualAuthProvider::Anthropic, AuthMode::Oauth) => "claude-oauth",
            (DualAuthProvider::Anthropic, AuthMode::ApiKey) => "claude-api",
            (DualAuthProvider::OpenAI, AuthMode::Oauth) => "openai-oauth",
            (DualAuthProvider::OpenAI, AuthMode::ApiKey) => "openai-api",
        }
    }

    /// Canonical session `provider_key` (the folded, route-free form).
    ///
    /// Unlike [`Self::runtime_provider_key`], the OAuth variants spell
    /// themselves out (`claude-oauth` / `openai-oauth`) instead of reusing the
    /// bare provider name. A session's `provider_key` is also written by
    /// `derive_session_provider_key` for sessions in *automatic* credential
    /// mode, where it is the bare name. Sharing one spelling made a deliberate
    /// OAuth pin indistinguishable from "auto" on restore, so restore promoted
    /// every Anthropic session to a hard OAuth pin and disabled the runtime's
    /// API-key fallback.
    pub const fn session_provider_key(self) -> &'static str {
        match (self.provider, self.mode) {
            (DualAuthProvider::Anthropic, AuthMode::Oauth) => "claude-oauth",
            (DualAuthProvider::Anthropic, AuthMode::ApiKey) => "claude-api",
            (DualAuthProvider::OpenAI, AuthMode::Oauth) => "openai-oauth",
            (DualAuthProvider::OpenAI, AuthMode::ApiKey) => "openai-api",
        }
    }

    /// Canonical CLI `--provider` argument value.
    pub const fn cli_provider_arg(self) -> &'static str {
        match (self.provider, self.mode) {
            (DualAuthProvider::Anthropic, AuthMode::Oauth) => "claude",
            (DualAuthProvider::Anthropic, AuthMode::ApiKey) => "anthropic-api",
            (DualAuthProvider::OpenAI, AuthMode::Oauth) => "openai",
            (DualAuthProvider::OpenAI, AuthMode::ApiKey) => "openai-api",
        }
    }
}

/// Resolve the explicit dual-auth mode that `runtime_provider` pins for a
/// specific provider.
///
/// Returns `None` (i.e. "auto") when `runtime_provider` is absent, does not pin
/// a dual-auth route, or pins the *other* dual-auth provider.
pub fn pinned_mode_for(
    provider: DualAuthProvider,
    runtime_provider: Option<&str>,
) -> Option<AuthMode> {
    let route = AuthRoute::parse(runtime_provider?)?;
    (route.provider == provider).then_some(route.mode)
}

/// Read `JCODE_RUNTIME_PROVIDER` and return the dual-auth route it pins, if any.
pub fn runtime_env_auth_route() -> Option<AuthRoute> {
    let value = jcode_env::var("JCODE_RUNTIME_PROVIDER").ok()?;
    AuthRoute::parse(&value)
}

/// Read `JCODE_RUNTIME_PROVIDER` and resolve the dual-auth mode it pins for a
/// specific provider (or `None` for "auto").
pub fn runtime_env_pinned_mode(provider: DualAuthProvider) -> Option<AuthMode> {
    pinned_mode_for(
        provider,
        jcode_env::var("JCODE_RUNTIME_PROVIDER").ok().as_deref(),
    )
}

#[cfg(test)]
mod tests;
