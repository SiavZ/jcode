// Purpose: Resolve credential type, account hints and OAuth usage windows for the active widget route.
// Invariants: Prefer server identity for remote sessions and never fill missing account windows from another login.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-auth-types/src/lib.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/active_method.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// └── crates/jcode-tui/src/tui/app/usage_reset_widget_tests.rs
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WidgetProviderKind {
    Anthropic,
    ClaudeCode,
    OpenAI,
    OpenCode,
    OpenRouter,
    CostBasedApiKey,
    Copilot,
    Gemini,
    Unknown,
}

impl WidgetProviderKind {
    fn from_provider_key(raw: Option<&str>) -> Self {
        match raw.map(|provider| provider.trim().to_ascii_lowercase()) {
            Some(provider)
                if matches!(
                    provider.as_str(),
                    "claude-code" | "claude_code" | "claudecode" | "claude code"
                ) =>
            {
                Self::ClaudeCode
            }
            Some(provider) if provider == "openrouter" => Self::OpenRouter,
            Some(provider) if matches!(provider.as_str(), "opencode" | "opencode-go") => {
                Self::OpenCode
            }
            Some(provider)
                if matches!(
                    provider.as_str(),
                    "bedrock" | "aws-bedrock" | "azure-openai"
                ) || crate::provider_catalog::openai_compatible_profile_by_id(&provider)
                    .is_some_and(|profile| profile.requires_api_key) =>
            {
                Self::CostBasedApiKey
            }
            Some(provider) if provider == "copilot" => Self::Copilot,
            Some(provider) if provider == "gemini" => Self::Gemini,
            Some(provider) if provider == "openai" => Self::OpenAI,
            Some(provider) if matches!(provider.as_str(), "anthropic" | "claude") => {
                Self::Anthropic
            }
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WidgetRouteInfo {
    pub(super) provider: WidgetProviderKind,
    pub(super) is_remote: bool,
}

pub(super) fn remote_oauth_account_label<'a>(
    server_label: Option<&'a str>,
    route_api_method: Option<&'a str>,
) -> Option<&'a str> {
    server_label
        .filter(|label| !label.is_empty() && !label.chars().any(char::is_control))
        .or_else(|| route_api_method.and_then(jcode_provider_core::oauth_account_label))
}

pub(super) fn remote_oauth_widget_usage_for_route(
    provider: crate::tui::info_widget::UsageProvider,
    route_api_method: Option<&str>,
    server_label: Option<&str>,
    quota_rejected: bool,
    output_tps: Option<f32>,
    lookup: impl FnOnce(&str) -> Option<crate::usage::AccountUsageSnapshot>,
) -> crate::tui::info_widget::UsageInfo {
    let snapshot = remote_oauth_account_label(server_label, route_api_method).and_then(lookup);
    remote_oauth_widget_usage(provider, snapshot.as_ref(), quota_rejected, output_tps)
}

pub(super) fn remote_oauth_widget_usage(
    provider: crate::tui::info_widget::UsageProvider,
    snapshot: Option<&crate::usage::AccountUsageSnapshot>,
    quota_rejected: bool,
    output_tps: Option<f32>,
) -> crate::tui::info_widget::UsageInfo {
    use crate::tui::info_widget::UsageInfo;
    let Some(snapshot) = snapshot else {
        return UsageInfo {
            provider,
            output_tps,
            limit_reached: quota_rejected,
            ..Default::default()
        };
    };
    let has_windows = snapshot.five_hour_ratio.is_some() || snapshot.seven_day_ratio.is_some();
    UsageInfo {
        provider,
        account_hint: snapshot
            .email
            .as_deref()
            .map(crate::tui::app::helpers::mask_email),
        primary_limit_label: snapshot.five_hour_ratio.and(snapshot.primary_label.clone()),
        five_hour: snapshot.five_hour_ratio.unwrap_or(0.0),
        five_hour_resets_at: snapshot.five_hour_ratio.and(
            snapshot.five_hour_resets_at.clone().or_else(|| {
                // Legacy wire snapshots carry the first available reset.
                snapshot
                    .resets_at
                    .clone()
                    .filter(|_| snapshot.seven_day_resets_at.is_none())
            }),
        ),
        secondary_limit_label: snapshot
            .seven_day_ratio
            .and(snapshot.secondary_label.clone()),
        seven_day: snapshot.seven_day_ratio.unwrap_or(0.0),
        seven_day_resets_at: snapshot.seven_day_ratio.and(
            snapshot.seven_day_resets_at.clone().or_else(|| {
                snapshot
                    .resets_at
                    .clone()
                    .filter(|_| snapshot.five_hour_ratio.is_none())
            }),
        ),
        output_tps,
        limit_reached: quota_rejected,
        available: snapshot.error.is_none() && has_windows,
        stale: provider == crate::tui::info_widget::UsageProvider::Anthropic
            && snapshot.error.is_some()
            && has_windows,
        ..Default::default()
    }
}

impl App {
    pub(super) fn widget_route_info(&self, model: Option<&str>) -> WidgetRouteInfo {
        let uses_remote_widget_metadata = self.is_remote || self.is_replay_runtime();
        let remote_provider_name = if uses_remote_widget_metadata {
            self.remote_header_provider_name()
        } else {
            None
        };
        let provider_name = if uses_remote_widget_metadata {
            remote_provider_name.as_deref()
        } else {
            Some(self.provider.name())
        };

        let provider_from_hint = WidgetProviderKind::from_provider_key(provider_name);
        let provider = if provider_name == Some("serverless") {
            WidgetProviderKind::from_provider_key(self.hosted_family(model))
        } else if provider_from_hint != WidgetProviderKind::Unknown {
            provider_from_hint
        } else {
            WidgetProviderKind::from_provider_key(
                model
                    .map(|model| crate::provider::resolve_model_capabilities(model, provider_name))
                    .and_then(|caps| caps.provider)
                    .as_deref(),
            )
        };

        WidgetRouteInfo {
            provider,
            is_remote: uses_remote_widget_metadata,
        }
    }

    /// Resolve the active credential (OAuth vs API key) for a dual-auth
    /// provider (Anthropic / OpenAI). This is the one place billing identity is
    /// decided for the info widget, regardless of transport:
    ///
    /// * Remote sessions use [`App::remote_resolved_credential`], which the
    ///   server resolved authoritatively from its live credentials.
    /// * Local sessions prefer the provider's *explicitly pinned* credential
    ///   ([`Provider::active_explicit_credential`]) so the widget reflects the
    ///   credential the next request will actually use the instant the user
    ///   switches OAuth<->API (model picker, `/accounts`, header toggle). That
    ///   read is in-memory and cache-free, so it never lingers on a stale
    ///   [`AuthStatus`] snapshot (cached up to 60s) or a `JCODE_RUNTIME_PROVIDER`
    ///   pin that drifted out of sync with the provider. When the provider is in
    ///   auto mode (no explicit pin) it falls back to
    ///   [`resolve_dual_credential_auth`] -- shared with the header tag and
    ///   model-switch line -- which is cheap (cached probe, no per-frame I/O).
    ///
    /// Returns `None` when neither transport can determine the credential (e.g.
    /// the server didn't report one, or no credentials are configured locally).
    pub(super) fn dual_credential_active(
        &self,
        route: WidgetRouteInfo,
        provider: jcode_provider_core::ActiveProvider,
    ) -> Option<crate::auth::ActiveCredential> {
        if route.is_remote {
            if let Some(resolved) = self.remote_resolved_credential {
                return Some(resolved.into());
            }

            // Older history payloads and replay snapshots may not carry the
            // resolved credential, but an explicitly pinned route still tells
            // us whether this is subscription OAuth or metered API-key usage.
            // Never guess from the provider family alone: doing so made an
            // unresolved OpenAI API session render cached subscription limits.
            return self
                .remote_credential_route_hint()
                .and_then(jcode_provider_core::AuthRoute::parse)
                .filter(|auth_route| auth_route.active_provider() == provider)
                .map(|auth_route| auth_route.resolved_credential().into());
        }

        // Authoritative, cache-free answer from the live provider whenever the
        // user has explicitly pinned a credential. This reflects exactly what the
        // next request will use, so an explicit OAuth<->API switch is visible on
        // the very next frame. For local sessions the requested `provider` always
        // matches the live active provider (the widget route is derived from
        // `self.provider.name()`), and remote sessions returned above, so the
        // pin maps onto the right dual-auth provider. Explicit reads do no disk
        // I/O, so the common per-frame path stays cheap; auto mode returns `None`
        // here and falls through to the cached heuristic below.
        if self.provider.name() == "serverless" {
            // The gateway may fail over. Its resolved credential supersedes the
            // requested pin, and an unknown credential stays unknown.
            return self.provider.active_resolved_credential().map(Into::into);
        }
        if let Some(resolved) = self.provider.active_explicit_credential() {
            return Some(resolved.into());
        }

        // Render path: use the non-blocking probe. `check_fast` blocks on a
        // cold/expired snapshot (~20-30ms of credential-file reads) directly on
        // the frame thread, which shows up as a periodic stall while typing.
        // `auth_status()` above already made this choice; these sibling
        // per-frame lookups must match it.
        let auth_status = crate::auth::AuthStatus::check_fast_nonblocking();
        let runtime_provider = active_runtime_provider_key();
        crate::auth::resolve_dual_credential_auth(
            provider,
            &auth_status,
            runtime_provider.as_deref(),
        )
        .map(|resolved| resolved.active)
    }

    pub(super) fn widget_auth_method(
        &self,
        route: WidgetRouteInfo,
    ) -> crate::tui::info_widget::AuthMethod {
        use crate::auth::ActiveCredential;
        use crate::tui::info_widget::AuthMethod;

        match route.provider {
            WidgetProviderKind::Anthropic => {
                match self
                    .dual_credential_active(route, jcode_provider_core::ActiveProvider::Claude)
                {
                    Some(ActiveCredential::OAuth) => AuthMethod::AnthropicOAuth,
                    Some(ActiveCredential::ApiKey) => AuthMethod::AnthropicApiKey,
                    None => AuthMethod::Unknown,
                }
            }
            WidgetProviderKind::OpenAI => {
                match self
                    .dual_credential_active(route, jcode_provider_core::ActiveProvider::OpenAI)
                {
                    Some(ActiveCredential::OAuth) => AuthMethod::OpenAIOAuth,
                    Some(ActiveCredential::ApiKey) => AuthMethod::OpenAIApiKey,
                    None => AuthMethod::Unknown,
                }
            }
            WidgetProviderKind::Gemini => {
                let credential = if route.is_remote {
                    self.remote_resolved_credential
                } else {
                    let status = crate::auth::AuthStatus::check_fast_nonblocking();
                    status
                        .gemini_credential
                        .filter(|_| status.gemini == crate::auth::AuthState::Available)
                };
                match credential {
                    Some(jcode_provider_core::ResolvedCredential::ApiKey) => AuthMethod::ApiKey,
                    Some(jcode_provider_core::ResolvedCredential::Oauth) => AuthMethod::GeminiOAuth,
                    None => AuthMethod::Unknown,
                }
            }
            // Providers below have no OAuth-vs-API-key ambiguity to resolve from
            // remote credentials; remote sessions render usage via
            // `widget_usage_info`'s `is_remote` handling, so report Unknown here
            // and let the local heuristics run only for local sessions.
            _ if route.is_remote => AuthMethod::Unknown,
            WidgetProviderKind::OpenCode => crate::tui::info_widget::AuthMethod::OpenCodeApiKey,
            WidgetProviderKind::OpenRouter => {
                let runtime_provider = active_runtime_provider_key();
                let transport_state =
                    crate::provider::openrouter::OpenRouterTransportState::from_current_env(
                        runtime_provider.as_deref(),
                    );
                if transport_state.is_real_openrouter() {
                    crate::tui::info_widget::AuthMethod::OpenRouterApiKey
                } else if transport_state.accrues_user_api_key_cost() {
                    crate::tui::info_widget::AuthMethod::ApiKey
                } else {
                    crate::tui::info_widget::AuthMethod::Unknown
                }
            }
            WidgetProviderKind::CostBasedApiKey => crate::tui::info_widget::AuthMethod::ApiKey,
            WidgetProviderKind::Copilot => crate::tui::info_widget::AuthMethod::CopilotOAuth,
            WidgetProviderKind::Unknown => crate::tui::info_widget::AuthMethod::Unknown,
            WidgetProviderKind::ClaudeCode => crate::tui::info_widget::AuthMethod::Unknown,
        }
    }

    pub(in crate::tui::app) fn openai_widget_account_email(&self) -> Option<String> {
        if crate::tui::is_ssh_remote() {
            return None;
        }
        if self.is_remote {
            self.remote_provider_oauth_email
                .as_ref()
                .map(|email| email.as_str().to_string())
        } else {
            self.provider.active_oauth_account_email()
        }
    }

    /// Masked email of the OAuth account this session's requests use. Comes
    /// from the session's own credential, never the global active login.
    pub(super) fn widget_account_hint(&self, provider: WidgetProviderKind) -> Option<String> {
        if crate::tui::is_ssh_remote() {
            return None;
        }
        let email = if self.is_remote {
            self.remote_provider_oauth_email
                .as_ref()
                .map(|email| email.as_str().to_string())
        } else if provider == WidgetProviderKind::OpenAI {
            // Same lookup the local OpenAI usage path already performs.
            self.openai_widget_account_email()
        } else {
            None
        };
        email
            .filter(|email| !email.trim().is_empty())
            .map(|email| crate::tui::app::helpers::mask_email(&email))
    }
}
