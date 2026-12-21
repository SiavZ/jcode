// Purpose: Compare current, default, recommended and allowlisted model routes.
// Invariants: Match provider and API method where known and retain the original list on an empty allowlist result.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_tests.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
use super::*;

/// Apply the `provider.model_picker_providers` allowlist (issue #460).
///
/// Each allowlist entry can name a provider label ("openai", "llama.cpp",
/// "anthropic"), a route api method ("claude-oauth", "openrouter",
/// "openai-compatible:myprofile"), or a bare openai-compatible profile id
/// ("myprofile"). Matching is case/format-insensitive via the shared provider
/// label normalizer. Routes for the active model are always kept so the
/// current selection never disappears from the picker, but only when their
/// provider and API method match the active route. A filter that
/// matches nothing falls back to the unfiltered list instead of an empty
/// picker.
pub(super) fn filter_routes_by_provider_allowlist(
    routes: Vec<crate::provider::ModelRoute>,
    allowlist: Option<&[String]>,
    current_model: &str,
    current_provider: &str,
    current_api_method: Option<&str>,
) -> Vec<crate::provider::ModelRoute> {
    use crate::provider::normalize_model_route_provider_label as normalize;

    let Some(allowlist) = allowlist else {
        return routes;
    };
    let allowed: Vec<String> = allowlist
        .iter()
        .map(|entry| normalize(entry))
        .filter(|entry| !entry.is_empty())
        .collect();
    if allowed.is_empty() {
        return routes;
    }

    let route_matches = |route: &crate::provider::ModelRoute| -> bool {
        let provider = normalize(&route.provider);
        let api_method = normalize(&route.api_method);
        // "openai-compatible:myprofile" normalizes to "openaicompatible:myprofile";
        // also expose the bare profile id for convenience.
        let profile_id = route
            .api_method
            .split_once(':')
            .map(|(_, profile)| normalize(profile))
            .unwrap_or_default();
        let account_base_method = route
            .api_method
            .split_once('@')
            .filter(|_| jcode_provider_core::oauth_account_label(&route.api_method).is_some())
            .map(|(method, _)| normalize(method));
        allowed.iter().any(|entry| {
            *entry == provider
                || *entry == api_method
                || account_base_method
                    .as_ref()
                    .is_some_and(|method| method == entry)
                || (!profile_id.is_empty() && *entry == profile_id)
                || crate::provider::model_route_provider_labels_match(&route.provider, entry)
        })
    };

    let route_is_current = |route: &crate::provider::ModelRoute| {
        route.model == current_model
            && crate::provider::model_route_provider_labels_match(&route.provider, current_provider)
            && current_api_method.is_none_or(|api_method| {
                crate::provider::ModelRouteApiMethod::parse(&route.api_method)
                    == crate::provider::ModelRouteApiMethod::parse(api_method)
                    && jcode_provider_core::oauth_account_label(&route.api_method)
                        == jcode_provider_core::oauth_account_label(api_method)
            })
    };
    let filtered: Vec<crate::provider::ModelRoute> = routes
        .iter()
        .filter(|route| route_is_current(route) || route_matches(route))
        .cloned()
        .collect();
    if filtered.is_empty() {
        routes
    } else {
        filtered
    }
}

pub(super) fn model_picker_route_is_current(
    model_name: &str,
    route: &PickerOption,
    current_model: &str,
    current_provider: &str,
    current_api_method: Option<&str>,
) -> bool {
    if model_name != current_model {
        return false;
    }
    if let Some(method) = current_api_method {
        use jcode_provider_core::AuthRoute;
        // Session credentials may use `openai-api` while the catalog uses
        // `openai-api-key`. Never fold two different named OAuth accounts.
        let same_credential =
            AuthRoute::parse_explicit_credential_prefix(method).is_some_and(|auth| {
                AuthRoute::parse_explicit_credential_prefix(&route.api_method) == Some(auth)
            });
        let method_matches = crate::provider::ModelRouteApiMethod::parse(&route.api_method)
            == crate::provider::ModelRouteApiMethod::parse(method)
            && jcode_provider_core::oauth_account_label(&route.api_method)
                == jcode_provider_core::oauth_account_label(method);
        if !same_credential && !method_matches {
            return false;
        }
        // In a hosted catalog the transport is `serverless` but the column
        // names the credential (e.g. `OpenAI (API key)`). Only a concrete
        // method identifies that row, not a model name shared across accounts.
        if current_provider.eq_ignore_ascii_case("serverless")
            && (same_credential || jcode_provider_core::oauth_account_label(method).is_some())
        {
            return true;
        }
    }
    // Remote sessions whose catalog arrives as names-only do not carry a
    // provider name, so `current_provider` is the generic "remote"
    // placeholder. The model name was synthesized into a real provider route
    // (Copilot/OpenAI/...), so a provider-label comparison would never match
    // and the current model would not preselect. Fall back to name-only
    // matching in that case.
    current_provider.trim().eq_ignore_ascii_case("remote")
        || jcode_provider_core::model_route_provider_labels_match(&route.provider, current_provider)
}

pub(super) const RECOMMENDED_MODELS: &[&str] = &[
    jcode_provider_core::DEFAULT_OPENAI_MODEL,
    jcode_provider_core::DEFAULT_CLAUDE_MODEL,
];

pub(super) fn model_picker_recommendation_rank(name: &str) -> usize {
    RECOMMENDED_MODELS
        .iter()
        .position(|model| *model == name)
        .unwrap_or(usize::MAX)
}

pub(super) fn model_picker_route_is_recommended(model_name: &str, route: &PickerOption) -> bool {
    RECOMMENDED_MODELS.contains(&model_name)
        && jcode_provider_core::model_route_metadata_is_recommended(
            model_name,
            &route.provider,
            &route.api_method,
            route.available,
        )
}

pub(super) fn model_picker_route_is_default(
    model_name: &str,
    route: &PickerOption,
    config_default_model: Option<&str>,
    config_default_provider: Option<&str>,
) -> bool {
    let Some(default_model) = config_default_model
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return false;
    };

    let selection = crate::provider::MultiProvider::default_model_selection_from_route(
        model_name,
        &route.api_method,
        &route.provider,
    );
    if default_model
        .split_once(':')
        .is_some_and(|(method, _)| jcode_provider_core::oauth_account_label(method).is_some())
    {
        return default_model == selection.model_spec;
    }
    let provider_matches = |provider: &str| {
        jcode_provider_core::model_route_provider_matches_key(
            selection.provider_key.as_deref(),
            &route.provider,
            provider,
        )
    };

    let model_matches_bare_or_exact = default_model == selection.model_spec
        || default_model == model_name
        || model_picker_provider_hint_from_model_spec(default_model)
            .map(|(_, bare_model)| bare_model == model_name)
            .unwrap_or(false);

    if let Some(default_provider) = config_default_provider
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return model_matches_bare_or_exact && provider_matches(default_provider);
    }

    if default_model == selection.model_spec {
        return true;
    }

    if let Some((provider_hint, bare_model)) =
        model_picker_provider_hint_from_model_spec(default_model)
    {
        return bare_model == model_name && provider_matches(provider_hint);
    }

    if let Some((bare_model, provider_label)) = default_model.rsplit_once('@') {
        return bare_model == model_name
            && jcode_provider_core::model_route_provider_labels_match(
                &route.provider,
                provider_label,
            );
    }

    // Legacy configs may only contain a bare model. In that case the persisted
    // data cannot identify the route, so keep the previous model-only marker.
    default_model == model_name
}
