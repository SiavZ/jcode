// Purpose: Choose viable model routes and rank pool members by generation, affinity and credential preference.
// Invariants: The active route is excluded. Failed credentials can disqualify siblings while separately labeled accounts remain eligible.
// Outbound module/file tree:
// crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/fallback_pick/tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick/unified_rank_account_tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick/unified_rank_tests.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── crates/jcode-provider-core/src/models/offline.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// └── crates/jcode-provider-core/src/route_method.rs
// Inbound consuming file tree:
// crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/fallback_pick/tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick/unified_rank_account_tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick/unified_rank_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/route_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
//! Pick the "next best" model route to fall back to after a provider error.
//!
//! When the active model/route fails (auth error, rate limit, provider outage,
//! a broken API key while an OAuth login still works, ...), the UI offers the
//! user a one-keypress switch to a usable alternative and resends the turn. This
//! module is the single, pure source of truth for *which* alternative to offer.
//!
//! It is intentionally provider-agnostic and side-effect free so it can be unit
//! tested exhaustively and reused by both the local and remote TUI paths.

use crate::{ModelRoute, ModelRouteApiMethod, model_route_provider_labels_match};

/// Whether an api_method authenticates via an OAuth / subscription login rather
/// than a metered API key. Subscription logins are preferred as fallbacks: they
/// are the most likely path to "just work" when an API key is broken/unfunded,
/// and they bill against a flat subscription instead of per-token cost.
fn api_method_is_oauth(api_method: &ModelRouteApiMethod) -> bool {
    matches!(
        api_method,
        ModelRouteApiMethod::ClaudeOAuth
            | ModelRouteApiMethod::OpenAIOAuth
            | ModelRouteApiMethod::CodeAssistOAuth
            | ModelRouteApiMethod::Antigravity
            | ModelRouteApiMethod::GrokBuild
            | ModelRouteApiMethod::ClaudeCode { .. }
    )
}

/// Rank a model by generation/quality. Lower is better. Curated ordering is
/// retained for known models, but discovered future GPT frontier generations
/// must not lose to every bundled model simply because they shipped later.
pub fn model_generation_rank(model: &str) -> usize {
    let canonical = crate::model_id::canonical(crate::model_id::slash_base(model));
    let normalized = crate::model_id::strip_date_suffix(&canonical);
    // Reserve a bounded range before curated ranks for future GPT generations.
    // Parse numeric components, not lexicographic strings (6.10 > 6.2).
    const CURATED_BASE: usize = 1_000_000;
    // The catalog puts the configured default first, not necessarily the
    // newest release. Rank newer flagships numerically whether bundled or
    // discovered, leaving older and specialized models in curated order.
    if let (Some(version), Some(default)) = (
        frontier_gpt_version(normalized),
        frontier_gpt_version(crate::DEFAULT_OPENAI_MODEL),
    ) && version > default
    {
        return CURATED_BASE - 1 - (version.0 * 1000 + version.1);
    }
    let position = |catalog: &[&str]| {
        catalog.iter().position(|candidate| {
            crate::model_id::strip_date_suffix(&crate::model_id::canonical(candidate))
                .eq_ignore_ascii_case(normalized)
        })
    };
    if let Some(position) =
        position(crate::ALL_CLAUDE_MODELS).or_else(|| position(crate::ALL_OPENAI_MODELS))
    {
        return CURATED_BASE + position;
    }
    usize::MAX
}

/// Only versioned GPT frontier routes are promoted. A newer mini/nano or
/// specialized modality is not a quality upgrade over a flagship. Unrecognized
/// providers and non-versioned aliases retain their stable catalog order.
fn frontier_gpt_version(model: &str) -> Option<(usize, usize)> {
    let rest = model.strip_prefix("gpt-")?;
    let (version, suffix) = rest.split_once('-').unwrap_or((rest, ""));
    if suffix.split('-').any(|part| {
        matches!(
            part,
            "mini" | "nano" | "spark" | "audio" | "image" | "realtime" | "search"
        )
    }) || version.contains('[')
        || suffix.contains('[')
    {
        return None;
    }
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    let version = match (major.parse::<usize>(), minor.parse::<usize>()) {
        (Ok(major), Ok(minor)) => (major, minor),
        // Aliases and overflowing versions are not comparable frontier releases.
        _ => return None,
    };
    (version.0 < 1000 && version.1 < 1000).then_some(version)
}

fn models_match(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn api_methods_match(a: &str, a_provider: &str, b: &str, b_provider: &str) -> bool {
    ModelRouteApiMethod::parse_for_provider(a, a_provider)
        == ModelRouteApiMethod::parse_for_provider(b, b_provider)
}

/// Extra context about the failure that triggered the fallback search.
#[derive(Debug, Clone, Copy, Default)]
pub struct FallbackPickOptions {
    /// The failure was a credential/auth failure (expired OAuth session,
    /// invalid API key, failed token refresh, ...). Every route that uses the
    /// same credential is equally broken, so:
    /// - when the failed api_method is known, all same-provider routes with
    ///   that method are excluded (not just the same model), and
    /// - when the failed api_method is unknown, all same-provider routes are
    ///   excluded because any of them could share the broken credential.
    pub credential_failure: bool,
}

/// Whether `error` looks like a credential/auth failure for the active route's
/// provider account (expired or revoked OAuth session, failed token refresh,
/// invalid API key). Used to widen the fallback exclusion set: a broken
/// credential breaks every model behind it, so offering a sibling model on the
/// same credential would fail identically.
pub fn error_looks_like_credential_failure(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    if crate::recovery::turn_stop_lowercase(&lower).is_some() {
        return false;
    }
    let markers = [
        "token refresh failed",
        "refresh token was previously rejected",
        "re-authenticate",
        "session has ended",
        "authentication_error",
        "invalid x-api-key",
        "invalid api key",
        "incorrect api key",
        "api key not valid",
        "token expired",
        "unauthorized",
        "oauth token expired",
        "no refresh token",
        "credentials have been revoked",
        "please log in again",
        "run /login",
        "run `/login",
        "api key not found",
        "login expired",
        "selected serverless account is unavailable",
        "selected serverless account is not in the uploaded vault",
        "selected serverless account is cooling down",
    ];
    crate::transport::has_rejected_oauth_grant(&lower)
        || markers.iter().any(|marker| lower.contains(marker))
}

/// Pick the index of the best alternative route to fall back to, given the
/// currently-selected route that just failed.
///
/// Ranking (lower tier wins; ties broken to keep the result stable and to
/// prefer subscription logins, then original catalog order):
///
/// 1. **Same model, different auth method** - e.g. the active `claude-api`
///    route's key is broken but a `claude-oauth` login for the *same* model is
///    available. This is the least disruptive switch (identical model, just a
///    different credential) and is exactly the case cross-provider failover
///    cannot currently handle.
/// 2. **Same provider, different model** - stay on the provider the user chose
///    when only a sibling model is usable.
/// 3. **Different provider** - last resort cross-provider hop.
///
/// Returns `None` when no *available* route other than the current one exists.
pub fn pick_next_fallback_route(
    routes: &[ModelRoute],
    current_model: &str,
    current_provider: &str,
    current_api_method: &str,
) -> Option<usize> {
    pick_next_fallback_route_with_options(
        routes,
        current_model,
        current_provider,
        current_api_method,
        FallbackPickOptions::default(),
    )
}

/// [`pick_next_fallback_route`] with failure-classification options.
pub fn pick_next_fallback_route_with_options(
    routes: &[ModelRoute],
    current_model: &str,
    current_provider: &str,
    current_api_method: &str,
    options: FallbackPickOptions,
) -> Option<usize> {
    let unknown_method = current_api_method.trim().is_empty();
    routes
        .iter()
        .enumerate()
        .filter(|(_, route)| route.available)
        .filter_map(|(index, route)| {
            let same_model = models_match(&route.model, current_model);
            let same_method = api_methods_match(
                &route.api_method,
                &route.provider,
                current_api_method,
                current_provider,
            );
            let same_provider =
                model_route_provider_labels_match(&route.provider, current_provider)
                    || models_match(&route.provider, current_provider);

            // Never offer the exact route that just failed. When the caller does
            // not know which auth method the failed route used (empty
            // `current_api_method`, e.g. a remote session without route
            // bookkeeping), any same-model route on the same provider could be
            // that exact failed route, so skip those too instead of offering
            // the user a "fallback" that is guaranteed to fail identically.
            if same_model && same_provider && (same_method || unknown_method) {
                return None;
            }

            // A credential failure breaks every route that authenticates with
            // the same credential, not just the failed model. Skip them all so
            // the offer is a route that can plausibly work.
            if options.credential_failure && same_provider && (same_method || unknown_method) {
                return None;
            }

            let tier = if same_model && !same_method {
                0
            } else if same_provider {
                1
            } else {
                2
            };

            // Within a tier, prefer subscription (OAuth) logins, then preserve
            // the catalog's original ordering for determinism.
            let prefers_oauth = u8::from(!api_method_is_oauth(&route.api_method_kind()));

            Some((
                tier,
                model_generation_rank(&route.model),
                prefers_oauth,
                index,
            ))
        })
        .min()
        .map(|(_, _, _, index)| index)
}

/// Pool key for a route's billing identity, matching the account pool's keys
/// (`claude:<label>`, `openai:<label>`, `anthropic-api`, `openai-api`, ...).
/// Unlabeled OAuth routes return `None` because they name no account.
pub fn route_pool_key(api_method: &str) -> Option<String> {
    let api_method = api_method.trim();
    if let Some((method, label)) = api_method.split_once('@') {
        let provider = match method {
            "claude-oauth" => "claude",
            "openai-oauth" => "openai",
            _ => return None,
        };
        return Some(format!("{provider}:{label}"));
    }
    if let Some(profile) = api_method.strip_prefix("openai-compatible:") {
        let profile = profile.trim();
        return (!profile.is_empty()).then(|| profile.to_string());
    }
    match api_method {
        "claude-oauth" | "openai-oauth" | "remote-catalog" | "current" | "openai-compatible"
        | "" => None,
        "claude-api" | "anthropic-api" | "anthropic-api-key" => Some("anthropic-api".into()),
        "openai-api" | "openai-api-key" => Some("openai-api".into()),
        "https" => Some("antigravity".into()),
        "code-assist-oauth" => Some("gemini".into()),
        "jcode-subscription" => Some("jcode".into()),
        "grok-build" | "grok-build-acp" => Some("grok-build".into()),
        other => Some(other.into()),
    }
}

/// [`route_pool_key`] for a route whose emitting provider is known. Antigravity's
/// official ACP transport reports the generic `acp` api_method, but its billing
/// identity is the same `antigravity` pool member as its legacy `https` routes.
pub fn route_pool_key_for_provider(api_method: &str, provider_label: &str) -> Option<String> {
    match ModelRouteApiMethod::parse_for_provider(api_method, provider_label) {
        ModelRouteApiMethod::Antigravity => Some("antigravity".into()),
        _ => route_pool_key(api_method),
    }
}

/// The single account-router ranking shared by every fallback path
/// (automatic countdown, manual Ctrl+Y offer, and server-side failover):
/// the user's pool order first, then the newest-generation model, then the
/// legacy affinity tiers, OAuth before API key, and catalog order.
///
/// Routes whose pool key is absent from `pool_members` rank after every
/// pooled route but are still eligible.
pub fn rank_fallback_routes(
    routes: &[ModelRoute],
    current_model: &str,
    current_provider: &str,
    current_api_method: &str,
    options: FallbackPickOptions,
    pool_members: &[String],
) -> Vec<usize> {
    let unknown_method = current_api_method.trim().is_empty();
    let mut ranked: Vec<_> = routes
        .iter()
        .enumerate()
        .filter(|(_, route)| route.available)
        .filter_map(|(index, route)| {
            let same_model = models_match(&route.model, current_model);
            // Different saved accounts are different credentials: a spent
            // `claude-oauth@fox` must not exclude `claude-oauth@otter`.
            let same_method = api_methods_match(
                &route.api_method,
                &route.provider,
                current_api_method,
                current_provider,
            ) && match (
                crate::oauth_account_label(&route.api_method),
                crate::oauth_account_label(current_api_method),
            ) {
                (Some(a), Some(b)) => a == b,
                // An unlabeled serverless source is the relay's default vault
                // account. A spent default must still account-route to an
                // explicitly named sibling instead of leaving the provider.
                (Some(_), None) => !current_provider.eq_ignore_ascii_case("serverless"),
                _ => true,
            };
            let same_provider =
                model_route_provider_labels_match(&route.provider, current_provider)
                    || models_match(&route.provider, current_provider);
            // The relay is named `serverless`, while catalog rows have names
            // like `Claude (work)`. Compare the qualified credential itself.
            if current_provider.eq_ignore_ascii_case("serverless")
                && same_method
                && route_pool_key(current_api_method).is_some()
                && (same_model || options.credential_failure)
            {
                return None;
            }
            if same_model && same_provider && (same_method || unknown_method) {
                return None;
            }
            if options.credential_failure && same_provider && (same_method || unknown_method) {
                return None;
            }
            let pool_position = route_pool_key_for_provider(&route.api_method, &route.provider)
                .and_then(|key| pool_members.iter().position(|member| *member == key))
                .unwrap_or(usize::MAX);
            let tier = if same_model && !same_method {
                0
            } else if same_provider {
                1
            } else {
                2
            };
            let prefers_oauth = u8::from(!api_method_is_oauth(&route.api_method_kind()));
            Some((
                (
                    pool_position,
                    model_generation_rank(&route.model),
                    tier,
                    prefers_oauth,
                ),
                index,
            ))
        })
        .collect();
    ranked.sort();
    ranked.into_iter().map(|(_, index)| index).collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod generation_tests {
    use super::*;

    #[test]
    fn frontier_versions_reject_aliases_invalid_numbers_and_overflow() {
        for model in [
            "gpt-latest",
            "gpt-6.x",
            "gpt-184467440737095516160.1",
            "gpt-6.1000",
        ] {
            assert_eq!(frontier_gpt_version(model), None, "{model}");
        }
        assert_eq!(frontier_gpt_version("gpt-6.2"), Some((6, 2)));
    }

    fn route(model: &str, provider: &str, api_method: &str) -> ModelRoute {
        ModelRoute {
            catalog_metadata: Default::default(),
            model: model.to_string(),
            provider: provider.to_string(),
            api_method: api_method.to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        }
    }

    #[test]
    fn prefers_latest_generation_over_catalog_order() {
        let routes = vec![
            route("claude-fable-5", "Anthropic", "claude-oauth"),
            route("claude-opus-5-5", "Anthropic", "claude-oauth"),
        ];
        let pick = pick_next_fallback_route(&routes, "gpt-6-astra", "OpenAI", "openai-oauth")
            .expect("fallback");
        assert_eq!(routes[pick].model, "claude-opus-5-5");
    }
}

#[cfg(test)]
mod unified_rank_tests;

#[cfg(test)]
mod unified_rank_account_tests;

#[cfg(test)]
mod missing_credential_tests {
    use super::error_looks_like_credential_failure;

    #[test]
    fn missing_cursor_credentials_count_as_credential_failure() {
        assert!(error_looks_like_credential_failure(
            "Cursor API key not found. Set CURSOR_API_KEY env var, or run `/login cursor` to configure."
        ));
        assert!(error_looks_like_credential_failure(
            "Cursor login expired (refresh failed). Run `cursor-agent login` or `/login cursor`."
        ));
    }
}

#[cfg(test)]
mod serverless_default_account_routing_tests {
    use super::*;

    #[test]
    fn spent_serverless_default_routes_to_named_same_provider_account() {
        let route = |model: &str, provider: &str, method: &str| ModelRoute {
            model: model.to_string(),
            provider: provider.to_string(),
            api_method: method.to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
            catalog_metadata: None,
        };
        let routes = vec![
            route(
                "claude-opus-5-5",
                "Claude (claude-otter)",
                "claude-oauth@claude-otter",
            ),
            route(
                "gpt-6.3-astra",
                "OpenAI (openai-otter)",
                "openai-oauth@openai-otter",
            ),
        ];
        let pool = vec![
            "openai:openai-otter".to_string(),
            "claude:claude-otter".to_string(),
        ];
        let ranked = rank_fallback_routes(
            &routes,
            "gpt-6.3-astra",
            "serverless",
            "openai-oauth",
            FallbackPickOptions {
                credential_failure: true,
            },
            &pool,
        );
        assert_eq!(ranked.first(), Some(&1));
    }
}
