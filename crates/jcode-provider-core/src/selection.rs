// Purpose: Translate session keys and model prefixes and consolidate duplicate catalog routes while retaining profile identity.
// Invariants: Only the current runtime prefix may be removed. Profile-scoped compatible routes win over generic aliases without changing bucket order.
// Outbound module/file tree:
// crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/selection/dedupe_tests.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// ├── crates/jcode-provider-core/src/selection/tests.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-core/src/catalog_metadata.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_names.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-core/src/selection/dedupe_tests.rs
// ├── crates/jcode-provider-core/src/selection/tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// └── crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
use crate::{ModelRoute, normalize_copilot_model_name};
use std::borrow::Cow;

mod identity;
pub use identity::{
    ActiveProvider, ProviderAvailability, auto_default_provider, fallback_sequence,
    parse_provider_hint, provider_from_model_key, provider_key, provider_label,
};

/// Translate a persisted session/runtime provider key (the `RuntimeKey`
/// stable-id or `ModelRouteApiMethod` vocabulary, e.g. `anthropic-api-key`,
/// `claude-oauth`, `openai-api-key`) into the CLI `--provider` argument value
/// (the `ProviderChoice` vocabulary, e.g. `anthropic-api`, `claude`,
/// `openai-api`).
///
/// These two vocabularies overlap but are NOT identical: the runtime key
/// distinguishes auth method (`anthropic-api-key` vs `claude-oauth`) while the
/// CLI `--provider` enum uses `anthropic-api` / `claude`. Passing a raw runtime
/// key straight to `--provider` makes clap reject it (`invalid value
/// 'anthropic-api-key'`) and the spawned process exits immediately.
///
/// Returns `None` when there is no clean, unambiguous CLI provider to pass; in
/// that case callers should omit the flag entirely and rely on the persisted
/// session (model + provider_key + route_api_method) to reconstruct the exact
/// route on resume.
pub fn cli_provider_arg_for_session_key(key: &str) -> Option<&'static str> {
    let normalized = key.trim().to_ascii_lowercase();
    let base = normalized
        .split_once(':')
        .map(|(prefix, _rest)| prefix)
        .unwrap_or(normalized.as_str());
    // Claude Code is a CLI-backed runtime, not a Claude auth mode. Check it
    // before the dual-auth alias table so it can never resolve to native Claude.
    if base == "claude-code" {
        return Some("claude-code");
    }
    // Dual-auth (Anthropic/OpenAI OAuth-vs-API) keys share one canonical alias
    // table, so the CLI arg never drifts from the route/runtime vocabularies.
    if let Some(route) = crate::auth_mode::AuthRoute::parse(base) {
        return Some(route.cli_provider_arg());
    }
    match base {
        "openrouter" => Some("openrouter"),
        "copilot" => Some("copilot"),
        "gemini" => Some("gemini"),
        "cursor" => Some("cursor"),
        "bedrock" => Some("bedrock"),
        "antigravity" => Some("antigravity"),
        "code-assist-oauth" | "google" => Some("google"),
        "grok-build" | "grok-build-acp" => Some("grok-build"),
        // openai-compatible / custom profiles, remote-catalog, current, and any
        // unknown key have no clean standalone CLI provider value (they need a
        // profile too), so omit the flag and let the persisted session route.
        _ => None,
    }
}

pub fn explicit_model_provider_prefix(model: &str) -> Option<(ActiveProvider, &'static str, &str)> {
    // `claude-code:` must be checked before every `claude*:` prefix so Claude
    // Code routes never fall through to the native Anthropic runtime.
    if let Some(rest) = model.strip_prefix("claude-code:") {
        Some((ActiveProvider::ClaudeCode, "claude-code:", rest))
    } else if let Some(rest) = model.strip_prefix("claude-api:") {
        Some((ActiveProvider::Claude, "claude-api:", rest))
    } else if let Some(rest) = model.strip_prefix("claude-oauth:") {
        Some((ActiveProvider::Claude, "claude-oauth:", rest))
    } else if let Some(rest) = model.strip_prefix("anthropic-api:") {
        // The dual-auth API-key key for Anthropic. It must route through the
        // native Messages runtime, not the same-named OpenAI-compatible
        // catalog profile, which drops reasoning effort and prompt caching.
        Some((ActiveProvider::Claude, "anthropic-api:", rest))
    } else if let Some(rest) = model.strip_prefix("claude:") {
        Some((ActiveProvider::Claude, "claude:", rest))
    } else if let Some(rest) = model.strip_prefix("anthropic:") {
        Some((ActiveProvider::Claude, "anthropic:", rest))
    } else if let Some(rest) = model.strip_prefix("openai-api:") {
        Some((ActiveProvider::OpenAI, "openai-api:", rest))
    } else if let Some(rest) = model.strip_prefix("openai-oauth:") {
        Some((ActiveProvider::OpenAI, "openai-oauth:", rest))
    } else if let Some(rest) = model.strip_prefix("openai:") {
        Some((ActiveProvider::OpenAI, "openai:", rest))
    } else if let Some(rest) = model.strip_prefix("copilot:") {
        Some((ActiveProvider::Copilot, "copilot:", rest))
    } else if let Some(rest) = model.strip_prefix("antigravity:") {
        Some((ActiveProvider::Antigravity, "antigravity:", rest))
    } else if let Some(rest) = model.strip_prefix("gemini:") {
        Some((ActiveProvider::Gemini, "gemini:", rest))
    } else if let Some(rest) = model.strip_prefix("cursor:") {
        Some((ActiveProvider::Cursor, "cursor:", rest))
    } else if let Some(rest) = model.strip_prefix("bedrock:") {
        Some((ActiveProvider::Bedrock, "bedrock:", rest))
    } else if let Some(rest) = model.strip_prefix("openrouter:") {
        Some((ActiveProvider::OpenRouter, "openrouter:", rest))
    } else {
        None
    }
}

pub fn model_name_for_provider(provider: ActiveProvider, model: &str) -> Cow<'_, str> {
    if matches!(provider, ActiveProvider::Claude)
        && let Some(canonical) = normalize_copilot_model_name(model)
    {
        return Cow::Borrowed(canonical);
    }
    Cow::Borrowed(model)
}

/// Strip a provider runtime's own routing prefix from a model id.
///
/// Session restore and the model picker speak in routing specs such as
/// `antigravity:gemini-3-flash`. `MultiProvider` peels the prefix off before
/// delegating, but `--provider <name>` hands the concrete runtime back to the
/// agent directly, so the prefixed spec reaches `Provider::set_model`
/// untouched. Storing it verbatim makes every later turn ask the backend for a
/// model whose id contains our prefix, which the backend has never heard of
/// (Antigravity answers HTTP 404 "Requested entity was not found." on turn 2
/// of any resumed session).
///
/// A runtime only ever puts a bare model id on the wire, so each runtime calls
/// this with its own prefix when accepting a model id. Only the runtime's own
/// prefix is stripped: a foreign prefix is a real routing error and must stay
/// visible rather than being silently reinterpreted as a local model.
pub fn strip_own_model_prefix<'a>(model: &'a str, own_prefix: &str) -> &'a str {
    let model = model.trim();
    match model.strip_prefix(own_prefix) {
        Some(rest) if !own_prefix.is_empty() => rest.trim(),
        _ => model,
    }
}

pub fn dedupe_model_routes(routes: Vec<ModelRoute>) -> Vec<ModelRoute> {
    use std::collections::HashMap;

    let mut deduped: Vec<ModelRoute> = Vec::with_capacity(routes.len());
    // Bucket candidate duplicates by (provider, model). The api_method match is
    // fuzzy (generic vs profile openai-compatible), so buckets keep a linear
    // scan, but each bucket only holds the handful of routes for one model.
    // The previous full `deduped.iter().position(..)` scan was O(n^2) over
    // 2000+ routes and showed up in server connect-burst profiles.
    let mut buckets: HashMap<(String, String), Vec<usize>> = HashMap::with_capacity(routes.len());

    for route in routes {
        let key = (route.provider.clone(), route.model.clone());
        let bucket = buckets.entry(key).or_default();

        if let Some(existing_idx) = bucket
            .iter()
            .copied()
            .find(|&idx| duplicate_route_api_method(&deduped[idx].api_method, &route.api_method))
        {
            if should_replace_duplicate_route(&deduped[existing_idx], &route) {
                deduped[existing_idx] = route;
            }
            continue;
        }

        bucket.push(deduped.len());
        deduped.push(route);
    }

    deduped
}

#[cfg(test)]
fn duplicate_model_route(existing: &ModelRoute, candidate: &ModelRoute) -> bool {
    existing.provider == candidate.provider
        && existing.model == candidate.model
        && duplicate_route_api_method(&existing.api_method, &candidate.api_method)
}

/// Reference O(n^2) dedupe used to prove the bucketed implementation above is
/// behavior-identical (see `bucketed_dedupe_matches_reference` test).
#[cfg(test)]
fn dedupe_model_routes_reference(routes: Vec<ModelRoute>) -> Vec<ModelRoute> {
    let mut deduped: Vec<ModelRoute> = Vec::with_capacity(routes.len());
    for route in routes {
        if let Some(existing_idx) = deduped
            .iter()
            .position(|existing| duplicate_model_route(existing, &route))
        {
            if should_replace_duplicate_route(&deduped[existing_idx], &route) {
                deduped[existing_idx] = route;
            }
            continue;
        }
        deduped.push(route);
    }
    deduped
}

fn duplicate_route_api_method(existing: &str, candidate: &str) -> bool {
    existing == candidate
        || (is_generic_openai_compatible_route(existing)
            && is_profile_openai_compatible_route(candidate))
        || (is_profile_openai_compatible_route(existing)
            && is_generic_openai_compatible_route(candidate))
}

fn is_generic_openai_compatible_route(api_method: &str) -> bool {
    api_method == "openai-compatible"
}

fn is_profile_openai_compatible_route(api_method: &str) -> bool {
    api_method.starts_with("openai-compatible:")
}

fn should_replace_duplicate_route(existing: &ModelRoute, candidate: &ModelRoute) -> bool {
    // A direct OpenAI-compatible provider can briefly appear twice in merged
    // catalogs: once as the generic transport and once as the named profile
    // transport. Keep the profile-scoped route so selection writes
    // `profile:model` rather than falling back to ambiguous generic routing.
    let existing_profile_scoped = is_profile_openai_compatible_route(&existing.api_method);
    let candidate_profile_scoped = is_profile_openai_compatible_route(&candidate.api_method);
    !existing_profile_scoped && candidate_profile_scoped
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod dedupe_tests;
