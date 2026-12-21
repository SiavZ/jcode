// Purpose: Select a matching model after activation and rank global and provider-specific defaults.
// Invariants: Honor compatible configured defaults, filter unavailable routes and keep curated ranking independent of live catalog lookup.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/frontier.rs
// ├── crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-base/src/auth/lifecycle/preferences.rs
// ├── crates/jcode-base/src/auth/lifecycle/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle/types.rs
// ├── crates/jcode-base/src/auth/model_routing_policy.rs
// ├── crates/jcode-base/src/provider/antigravity.rs
// ├── crates/jcode-base/src/provider/copilot.rs
// ├── crates/jcode-base/src/provider/cursor.rs
// ├── crates/jcode-base/src/provider/gemini.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/copilot/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking/defaults.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking/providers.rs
// └── crates/jcode-base/src/auth/lifecycle_tests/selection.rs
use super::frontier::newest_frontier_release;
use super::preferences::*;
use super::{
    AuthActivationResult, ModelRoute, model_routing_policy, normalized_auth_provider_id,
    ranked_flagship_for_provider, route_matches_activation, selectable_route,
};

pub fn provider_model_to_select_after_auth(
    activation: &AuthActivationResult,
    selected_model: Option<&str>,
    routes: &[ModelRoute],
) -> Option<String> {
    let matching_routes = routes
        .iter()
        .filter(|route| selectable_route(route) && route_matches_activation(route, activation))
        .collect::<Vec<_>>();
    if matching_routes.is_empty() {
        return None;
    }

    let selected_model = selected_model
        .map(str::trim)
        .filter(|model| !model.is_empty());
    if let Some(selected) = selected_model
        && matching_routes.iter().any(|route| route.model == selected)
    {
        let same_model_wrong_route_exists = routes.iter().any(|route| {
            selectable_route(route)
                && route.model == selected
                && !route_matches_activation(route, activation)
        });
        if same_model_wrong_route_exists {
            return Some(selected.to_string());
        }
        return None;
    }

    if let Some(activated_model) = activation
        .activated_model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        && matching_routes
            .iter()
            .any(|route| route.model == activated_model)
    {
        return Some(activated_model.to_string());
    }

    // No usable current model and no activation-supplied model: fall back to the
    // best available route. Plain catalog order would pick whatever the live
    // catalog happened to list first (e.g. `claude-haiku-4-5-...` ahead of
    // `claude-opus-4-8`), so an Anthropic API-key login would auto-select Haiku
    // instead of the provider's flagship default. When the provider has a
    // curated flagship-first preference order, pick the highest-ranked matching
    // route; ties and unranked providers preserve catalog order.
    let orders = provider_preferred_model_orders(activation);
    if !orders.is_empty() {
        // 1. Auto-promote a brand-new frontier release that is not yet in the
        //    curated list. Model ids in these families encode their version
        //    (`gpt-5.5`, `claude-opus-4-8`), so a strictly-newer *pure* flagship
        //    id (no cheap/specialized suffix) should become the default the day
        //    it ships, without waiting for a code change.
        if let Some(newer) = newest_frontier_release(activation, &matching_routes) {
            return Some(newer);
        }
        // 2. Otherwise pick the best curated model by quality order.
        return matching_routes
            .iter()
            .min_by_key(|route| preferred_model_rank(orders, &route.model))
            .map(|route| route.model.clone());
    }

    if let Some(provider_id) = activation.provider_id.as_deref()
        && let Some(newest_model) =
            crate::provider_catalog::newest_released_model_for_openai_compatible_profile(
                provider_id,
            )
        && matching_routes
            .iter()
            .any(|route| route.model == newest_model)
    {
        return Some(newest_model);
    }

    matching_routes.first().map(|route| route.model.clone())
}

/// Reconcile a provider after auth while preserving an explicit configured
/// default when that model is available for the activated provider.
pub fn provider_model_to_select_after_auth_with_configured_default(
    activation: &AuthActivationResult,
    configured_model: Option<&str>,
    selected_model: Option<&str>,
    routes: &[ModelRoute],
) -> Option<String> {
    let configured_model = configured_model
        .map(str::trim)
        .filter(|model| !model.is_empty());
    // `config.provider.default_model` is persisted by the model picker as a
    // full model spec that may carry an explicit provider/credential prefix
    // (e.g. `claude-oauth:claude-sonnet-5`, issue: default model reverts to
    // Opus after /login or /refresh-model-list). `route.model` is always the
    // bare id, so compare against the prefix-stripped form or this branch
    // never matches and silently falls through to the flagship-first
    // fallback below.
    let configured_bare = configured_model.map(|model| {
        jcode_provider_core::selection::explicit_model_provider_prefix(model)
            .map(|(_, _, bare)| bare)
            .unwrap_or(model)
    });
    if let Some(configured) = configured_bare
        && routes.iter().any(|route| {
            selectable_route(route)
                && route.model == configured
                && route_matches_activation(route, activation)
        })
        && selected_model.map(str::trim) != Some(configured)
    {
        return Some(configured.to_string());
    }

    provider_model_to_select_after_auth(activation, selected_model, routes)
}

/// Pick the strongest model among `models` for `provider_id`, using the same
/// flagship-first order and new-release auto-promotion as post-login
/// selection. Unlike [`provider_model_to_select_after_auth`] this does not
/// filter by route identity, so clients that already scoped the candidates to
/// one provider (Desktop's provider switcher, Copilot tier detection) can rank
/// them directly. Returns `None` when the provider has no curated order or no
/// candidate is recognized, so callers keep their own fallback.
pub fn preferred_model_for_provider(provider_id: &str, models: &[&str]) -> Option<String> {
    if let Some(ranked) = ranked_flagship_for_provider(provider_id, models) {
        return Some(ranked);
    }
    let provider_id = normalized_auth_provider_id(Some(provider_id))
        .map(str::to_string)
        .unwrap_or_else(|| provider_id.trim().to_ascii_lowercase());
    crate::provider_catalog::newest_released_model_for_openai_compatible_profile(&provider_id)
        .filter(|newest| models.contains(&newest.as_str()))
}

/// The model a fresh session starts on for one provider login, before any
/// live catalog is fetched. `None` for providers Jcode cannot run (or that
/// need a catalog to name a model, such as OpenRouter).
pub fn default_model_for_provider(provider_id: &str) -> Option<&'static str> {
    match provider_id.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-api" | "anthropic" | "anthropic-api" => {
            Some(jcode_provider_core::DEFAULT_CLAUDE_MODEL)
        }
        "openai" | "openai-api" | "codex" => Some(jcode_provider_core::DEFAULT_OPENAI_MODEL),
        "copilot" => Some(crate::provider::copilot::DEFAULT_MODEL),
        "gemini" => Some(crate::provider::gemini::DEFAULT_MODEL),
        "antigravity" => Some(crate::provider::antigravity::DEFAULT_FALLBACK_MODEL),
        "cursor" => Some(crate::provider::cursor::DEFAULT_MODEL),
        _ => None,
    }
}

/// Predict the provider and model a first session will use once onboarding
/// finishes with these logins (already connected plus selected imports).
/// Mirrors the strongest-route choice the runtime applies after an import
/// ([`globally_preferred_default_route`]), so UIs can show the real identity
/// instead of asking the user to choose. Ties keep the caller's order.
/// Returns `(provider_id, model)`.
pub fn onboarding_default_selection(provider_ids: &[&str]) -> Option<(String, String)> {
    let routes: Vec<ModelRoute> = provider_ids
        .iter()
        .filter_map(|id| {
            default_model_for_provider(id).map(|model| ModelRoute {
                catalog_metadata: None,
                model: model.to_string(),
                provider: id.trim().to_string(),
                api_method: jcode_provider_core::AuthRoute::parse(id)
                    .map_or("", |r| r.route_api_method())
                    .to_owned(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            })
        })
        .collect();
    globally_preferred_default_route(&routes).map(|route| (route.provider, route.model))
}

/// Pick the strongest available route across every authenticated provider.
///
/// This is intentionally separate from [`provider_model_to_select_after_auth`],
/// which keeps normal re-authentication scoped to the provider that changed.
/// First-run onboarding can use this global selector after importing multiple
/// accounts. Returning the complete route preserves OAuth/API-key/profile
/// identity when the caller applies the selection.
pub fn globally_preferred_default_route(routes: &[ModelRoute]) -> Option<ModelRoute> {
    use jcode_provider_core::ModelRouteApiMethod::{
        AnthropicApiKey, ClaudeOAuth, OpenAIApiKey, OpenAIOAuth,
    };
    // Importing both credential types isn't permission to upgrade from a
    // subscription to metered requests when the catalogs differ or a login
    // is cooling down. Explicit picker and API-only routes remain available.
    let openai_login = routes.iter().any(|r| r.api_method_kind() == OpenAIOAuth);
    let claude_login = routes.iter().any(|r| r.api_method_kind() == ClaudeOAuth);
    routes
        .iter()
        .enumerate()
        .filter(|(_, route)| {
            selectable_route(route)
                && match route.api_method_kind() {
                    OpenAIApiKey => !openai_login,
                    AnthropicApiKey => !claude_login,
                    _ => true,
                }
        })
        .min_by_key(|(catalog_index, route)| {
            (globally_preferred_model_rank(&route.model), *catalog_index)
        })
        .map(|(_, route)| route.clone())
}

fn globally_preferred_model_rank(model: &str) -> (u8, usize) {
    let normalized = normalize_model_for_preference(model);
    let openai_default = normalize_model_for_preference(jcode_provider_core::DEFAULT_OPENAI_MODEL);
    let claude_default = normalize_model_for_preference(jcode_provider_core::DEFAULT_CLAUDE_MODEL);

    // Future discovered GPT flagships rank ahead of the bundled default,
    // exactly as they do for provider/account fallback selection.
    let generation = jcode_provider_core::model_generation_rank(model);
    let default_generation =
        jcode_provider_core::model_generation_rank(jcode_provider_core::DEFAULT_OPENAI_MODEL);
    let newer_gpt = model_routing_policy::parse_gpt_frontier_version(&normalized).is_some()
        && generation < default_generation;
    if newer_gpt || normalized == openai_default {
        return (0, generation);
    }
    // Previous OpenAI flagship profile, then the clean release id some catalogs
    // expose instead of jcode's Sol route. Both still outrank the Claude default.
    if normalized == "gpt-5.6-sol" {
        return (1, 0);
    }
    if normalized == "gpt-5.6" {
        return (1, 1);
    }
    if normalized == claude_default {
        return (2, 0);
    }
    if let Some(position) = normalized_preference_order(crate::provider::ALL_CLAUDE_MODELS)
        .iter()
        .position(|candidate| *candidate == normalized)
    {
        return (3, position);
    }
    if let Some(position) = normalized_preference_order(crate::provider::ALL_OPENAI_MODELS)
        .iter()
        .position(|candidate| *candidate == normalized)
    {
        return (4, position);
    }

    // Unknown provider families retain catalog order as the final fallback.
    (5, usize::MAX)
}
