// Purpose: Resolve login identities, validate available catalog routes and construct provider-qualified model switch requests.
// Invariants: Typed requests override hints. Route matching preserves credential method, managed subscription and compatible namespace boundaries.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/frontier.rs
// ├── crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-base/src/auth/lifecycle/preferences.rs
// ├── crates/jcode-base/src/auth/lifecycle/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle/types.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/model_routing_policy.rs
// ├── crates/jcode-base/src/auth/openrouter_catalog_snapshot.json
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-app-core/src/server/account_switch.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/provider_control/auth_change.rs
// ├── crates/jcode-app-core/src/server/provider_control/deferred_operations.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/provider_hints.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog.rs
// ├── crates/jcode-base/src/auth/copilot_enterprise_tests.rs
// ├── crates/jcode-base/src/auth/doctor.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/activation_matrix.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking/defaults.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking/providers.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/selection.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/cerebras.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/matrix.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/rejection.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/antigravity.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
// ├── crates/jcode-provider-grok-build-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/default_selection.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// └── crates/jcode-tui/src/tui/app/saved_account_route_tests.rs
use crate::protocol::{AuthChanged, CatalogNamespace, RuntimeProviderKey};
use crate::provider::activation::{ProviderActivation, RuntimeProviderId};
use crate::provider::{ModelRoute, copilot::selectable_route};
use jcode_provider_core::ActiveProvider;

#[path = "model_routing_policy.rs"]
mod model_routing_policy;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthActivationRequest {
    pub legacy_provider_hint: Option<String>,
    pub auth: Option<AuthChanged>,
}

impl AuthActivationRequest {
    pub fn new(legacy_provider_hint: Option<String>, auth: Option<AuthChanged>) -> Self {
        Self {
            legacy_provider_hint,
            auth,
        }
    }

    pub fn provider_id(&self) -> Option<String> {
        self.auth
            .as_ref()
            .map(|auth| auth.provider.as_str().to_string())
            .or_else(|| self.legacy_provider_hint.clone())
            .and_then(|provider| {
                normalized_auth_provider_id(Some(provider.as_str())).map(str::to_string)
            })
    }

    pub fn expected_runtime(&self) -> Option<&RuntimeProviderKey> {
        self.auth
            .as_ref()
            .and_then(|auth| auth.expected_runtime.as_ref())
    }

    pub fn expected_catalog_namespace(&self) -> Option<&CatalogNamespace> {
        self.auth
            .as_ref()
            .and_then(|auth| auth.expected_catalog_namespace.as_ref())
    }
}

impl AuthActivationResult {
    pub fn model_switch_request(&self, current_provider_name: &str, model: &str) -> String {
        model_switch_request_for_provider_id(
            self.provider_id.as_deref(),
            current_provider_name,
            model,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthCatalogInvariantReport {
    pub applicable: bool,
    pub provider_id: Option<String>,
    pub provider_label: Option<String>,
    pub selectable_provider_routes: usize,
    pub selected_model: Option<String>,
    pub selected_model_matches_provider_route: bool,
    pub route_sample: Vec<String>,
}

impl AuthCatalogInvariantReport {
    pub fn ok(&self) -> bool {
        !self.applicable
            || (self.selectable_provider_routes > 0 && self.selected_model_matches_provider_route)
    }

    pub fn warning_message(&self) -> Option<String> {
        if self.ok() {
            return None;
        }

        let provider = self
            .provider_label
            .as_deref()
            .or(self.provider_id.as_deref())
            .unwrap_or("provider");
        let selected = self.selected_model.as_deref().unwrap_or("none");
        let sample = if self.route_sample.is_empty() {
            "none".to_string()
        } else {
            self.route_sample.join(", ")
        };
        Some(format!(
            "\n\n**Auth Model Catalog Warning**\n\nExpected selectable {provider} model routes after auth, but found {} matching route(s). Selected model: `{selected}`. Matching route sample: {sample}.",
            self.selectable_provider_routes
        ))
    }
}

pub fn validate_catalog_invariants(
    activation: &AuthActivationResult,
    selected_model: Option<&str>,
    routes: &[ModelRoute],
) -> AuthCatalogInvariantReport {
    let provider_id = activation.provider_id.clone();
    let provider_label = activation.provider_label.clone();
    let applicable = provider_id.is_some() || provider_label.is_some();
    let selected_model = selected_model
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(ToString::to_string);

    let matching_routes = routes
        .iter()
        .filter(|route| selectable_route(route) && route_matches_activation(route, activation))
        .collect::<Vec<_>>();
    let selected_model_matches_provider_route = selected_model
        .as_ref()
        .is_some_and(|selected| matching_routes.iter().any(|route| route.model == *selected));
    let route_sample = matching_routes
        .iter()
        .take(5)
        .map(|route| format!("`{}` via {}", route.model, route.api_method))
        .collect::<Vec<_>>();

    AuthCatalogInvariantReport {
        applicable,
        provider_id,
        provider_label,
        selectable_provider_routes: matching_routes.len(),
        selected_model,
        selected_model_matches_provider_route,
        route_sample,
    }
}

mod frontier;
mod identity;
mod ranking;
mod types;
pub use identity::normalized_auth_provider_id;
use identity::normalized_login_provider_id;
pub use ranking::ranked_flagship_for_provider;
pub use types::AuthActivationResult;
mod preferences;
mod selection;
pub use selection::*;

fn route_matches_activation(route: &ModelRoute, activation: &AuthActivationResult) -> bool {
    let api_method = route.api_method_kind();
    let Some(provider_id) = activation.provider_id.as_deref() else {
        if let Some(label) = activation.provider_label.as_deref()
            && route.provider.eq_ignore_ascii_case(label)
        {
            return true;
        }
        return false;
    };

    if api_method.matches_openai_compatible_profile(provider_id) {
        return true;
    }

    if route.api_method.eq_ignore_ascii_case(provider_id) {
        return true;
    }

    match provider_id {
        "claude" => {
            return matches!(
                api_method,
                crate::provider::ModelRouteApiMethod::ClaudeOAuth
            );
        }
        "claude-api" => {
            return route.provider.eq_ignore_ascii_case("Anthropic")
                && matches!(
                    api_method,
                    crate::provider::ModelRouteApiMethod::AnthropicApiKey
                );
        }
        "openai" => {
            return matches!(
                api_method,
                crate::provider::ModelRouteApiMethod::OpenAIOAuth
            );
        }
        "openai-api" => {
            return matches!(
                api_method,
                crate::provider::ModelRouteApiMethod::OpenAIApiKey
            );
        }
        "gemini" => {
            return matches!(
                api_method,
                crate::provider::ModelRouteApiMethod::CodeAssistOAuth
                    | crate::provider::ModelRouteApiMethod::GeminiApiKey
            );
        }
        "antigravity" => {
            // Antigravity routes carry the `https` api_method and display
            // provider `"Antigravity"`, while the login descriptor label is
            // `"Google (Antigravity)"`, so match explicitly like the other
            // native credential routes above.
            return matches!(
                api_method,
                crate::provider::ModelRouteApiMethod::Antigravity
            ) || route.provider.eq_ignore_ascii_case("Antigravity");
        }
        "jcode" => {
            // Jcode subscription routes deliberately keep their managed public
            // identity even though the runtime reuses OpenRouter transport code.
            return matches!(
                api_method,
                crate::provider::ModelRouteApiMethod::JcodeSubscription
            );
        }
        "grok-build" => {
            return matches!(api_method, crate::provider::ModelRouteApiMethod::GrokBuild);
        }
        "claude-code" => {
            return api_method.is_claude_code();
        }
        "azure-openai" => {
            // Azure OpenAI reuses the OpenRouter transport (configured via Azure
            // env), so its routes carry the `openrouter` api_method while keeping
            // the `azure-openai` runtime identity.
            return matches!(api_method, crate::provider::ModelRouteApiMethod::OpenRouter);
        }
        _ => {}
    }

    // OpenAI-compatible auth has a concrete catalog namespace. Accepting a
    // matching display label or generic `openai-compatible` route as success can
    // hide stale/mixed catalogs, especially when providers share model IDs.
    // Legacy/local TUI auth notifications only carry the provider label, so
    // derive this constraint from the normalized profile id as well as explicit
    // protocol metadata.
    if crate::provider_catalog::openai_compatible_profile_by_id(provider_id).is_some()
        || activation.expected_runtime.as_deref() == Some("openai-compatible")
        || activation.expected_catalog_namespace.is_some()
    {
        return false;
    }

    if let Some(label) = activation.provider_label.as_deref()
        && route.provider.eq_ignore_ascii_case(label)
    {
        return true;
    }

    false
}

/// Pick the preferred first-run provider when the machine already has working
/// OpenAI and/or Anthropic credentials. Keep this aligned with
/// `jcode_provider_core::auto_default_provider`: Claude wins when both families
/// are available, and OAuth wins over an API key within the same family.
///
/// Returning the auth-specific provider id (`openai` vs `openai-api`, `claude`
/// vs `claude-api`) matters because post-login activation uses it to select the
/// matching route and its strongest available model.
pub fn preferred_frontier_auth_provider(status: &crate::auth::AuthStatus) -> Option<&'static str> {
    use crate::auth::AuthState;

    if status.anthropic.state == AuthState::Available {
        if status.anthropic.has_oauth && status.anthropic.oauth_state == AuthState::Available {
            return Some("claude");
        }
        if status.anthropic.has_api_key {
            return Some("claude-api");
        }
        return Some("claude");
    }

    if status.openai == AuthState::Available {
        if status.openai_has_oauth && status.openai_oauth_state == AuthState::Available {
            return Some("openai");
        }
        if status.openai_has_api_key {
            return Some("openai-api");
        }
        // Preserve compatibility with older/partial status snapshots that only
        // populated the aggregate state.
        return Some("openai");
    }

    None
}

pub fn provider_display_label(provider_id: Option<&str>) -> Option<String> {
    let provider = normalized_auth_provider_id(provider_id)?;
    if provider == "azure-openai" {
        return Some("Azure OpenAI".to_string());
    }
    crate::provider_catalog::openai_compatible_profile_by_id(provider)
        .map(|profile| profile.display_name.to_string())
        .or_else(|| {
            crate::provider_catalog::resolve_login_provider(provider)
                .map(|descriptor| descriptor.display_name.to_string())
        })
        .or_else(|| Some(provider.to_string()))
}

#[path = "lifecycle_activation.rs"]
mod activation;
pub use activation::*;

pub fn model_switch_request_for_provider_id(
    provider_id: Option<&str>,
    _provider_name: &str,
    model: &str,
) -> String {
    match normalized_auth_provider_id(provider_id) {
        Some("azure-openai") => format!("openrouter:{}", model),
        Some(profile_id)
            if profile_id != "azure-openai"
                && crate::provider_catalog::openai_compatible_profile_by_id(profile_id)
                    .is_some() =>
        {
            format!("{}:{}", profile_id, model)
        }
        Some("claude") => format!("claude-oauth:{}", model),
        Some("claude-api") => format!("claude-api:{}", model),
        Some("openai") => format!("openai-oauth:{}", model),
        Some("openai-api") => format!("openai-api:{}", model),
        Some("openrouter") => format!("openrouter:{}", model),
        Some("jcode") => model.to_string(),
        Some("grok-build") => crate::provider::grok_build_model_spec(model),
        Some("claude-code") => crate::provider::claude_code_model_spec(model),
        Some("bedrock") => format!("bedrock:{}", model),
        Some("cursor") => format!("cursor:{}", model),
        Some("copilot") => format!("copilot:{}", model),
        Some("gemini") => format!("gemini:{}", model),
        Some("antigravity") => format!("antigravity:{}", model),
        _ => model.to_string(),
    }
}

#[cfg(test)]
#[path = "lifecycle_tests/mod.rs"]
mod tests;

#[cfg(test)]
mod real_catalog_tests {
    /// Snapshot of the real OpenRouter `/models` catalog (466 ids, Oct 2026).
    /// Includes the hazards a synthetic list misses: `:batch` variants,
    /// `~anthropic/claude-opus-latest` aliases, and newer non-Claude releases
    /// (`mistralai/mistral-large-4-0`) that recency alone would pick.
    const OPENROUTER_IDS: &str = include_str!("openrouter_catalog_snapshot.json");

    #[test]
    fn real_openrouter_catalog_ranks_to_claude_opus_flagship() {
        let ids: Vec<String> = serde_json::from_str(OPENROUTER_IDS).expect("snapshot");
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        assert_eq!(
            super::ranked_flagship_for_provider("openrouter", &refs).as_deref(),
            Some("anthropic/claude-opus-5.5")
        );
    }
}
