// Purpose: Resolve provider route prices and estimate request costs from native token counters.
// Invariants: Curated rates precede endpoint and catalog estimates. Unknown metered prices stay absent and non-finite costs are discarded.
// Outbound module/file tree:
// crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/model_pricing.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider/pricing/auth_memo.rs
// ├── crates/jcode-base/src/provider/pricing/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── crates/jcode-usage-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/pricing/tests.rs
// ├── crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/tests/agent_failover.rs
// ├── crates/jcode-base/src/provider/tests/catalog_memo.rs
// └── crates/jcode-base/src/provider/tests/fork_identity.rs

mod auth_memo;
pub(crate) use auth_memo::{
    anthropic_oauth_pricing, auth_pricing_generation, invalidate_auth_pricing_memos,
    openai_effective_auth_mode,
};

use super::{ALL_OPENAI_MODELS, openrouter};
use crate::provider::models::provider_for_model;
use jcode_provider_core::pricing as core_pricing;
use jcode_provider_core::{RouteCheapnessEstimate, RouteCostConfidence, RouteCostSource};

#[cfg(test)]
pub(crate) fn anthropic_api_pricing(model: &str) -> Option<RouteCheapnessEstimate> {
    core_pricing::anthropic_api_pricing(model)
}

pub(crate) fn openai_oauth_pricing(model: &str) -> RouteCheapnessEstimate {
    core_pricing::openai_oauth_pricing(model)
}

pub(crate) fn copilot_pricing(model: &str) -> RouteCheapnessEstimate {
    let zero_premium_mode = matches!(
        jcode_env::var("JCODE_COPILOT_PREMIUM").ok().as_deref(),
        Some("0")
    );
    core_pricing::copilot_pricing(model, zero_premium_mode)
}

pub(crate) fn openrouter_pricing_from_model_pricing(
    pricing: &openrouter::ModelPricing,
    source: RouteCostSource,
    confidence: RouteCostConfidence,
    note: Option<String>,
) -> Option<RouteCheapnessEstimate> {
    core_pricing::openrouter_pricing_from_token_prices(
        pricing.prompt.as_deref(),
        pricing.completion.as_deref(),
        pricing.input_cache_read.as_deref(),
        source,
        confidence,
        note,
    )
}

pub(crate) fn openrouter_route_pricing(
    model: &str,
    provider: &str,
) -> Option<RouteCheapnessEstimate> {
    let (model, pinned_provider) = openrouter::parse_model_spec(model);
    let provider = pinned_provider
        .as_ref()
        .map(|pin| pin.name.as_str())
        .unwrap_or(provider);
    let cache = openrouter::load_endpoints_disk_cache_public(&model);
    if let Some((endpoints, _)) = cache.as_ref() {
        if provider == "auto"
            && let Some(best) = endpoints.first()
        {
            return openrouter_pricing_from_model_pricing(
                &best.pricing,
                RouteCostSource::OpenRouterEndpoint,
                RouteCostConfidence::High,
                Some(format!(
                    "OpenRouter auto route currently prefers {}",
                    best.provider_name
                )),
            );
        }
        if let Some(endpoint) = endpoints.iter().find(|ep| ep.provider_name == provider) {
            return openrouter_pricing_from_model_pricing(
                &endpoint.pricing,
                RouteCostSource::OpenRouterEndpoint,
                RouteCostConfidence::High,
                Some(format!("OpenRouter endpoint pricing for {}", provider)),
            );
        }
    }

    openrouter::load_model_pricing_disk_cache_public(&model).and_then(|pricing| {
        openrouter_pricing_from_model_pricing(
            &pricing,
            RouteCostSource::OpenRouterCatalog,
            RouteCostConfidence::Medium,
            Some("OpenRouter model catalog pricing".to_string()),
        )
    })
}

fn usd_to_micros(usd: f64) -> u64 {
    (usd * 1_000_000.0).round() as u64
}

/// Unified metered per-token pricing resolver for any provider/model pair.
///
/// `source_key` is the cross-provider activity key (see
/// [`crate::provider_activity::source_key_for_provider_label`]), e.g.
/// `claude:api-key`, `openai:api-key`, `openrouter`,
/// `openai-compatible:deepseek`, `bedrock`.
///
/// Resolution order:
///   1. Curated static tables (exact, hand-reviewed) for Anthropic/OpenAI.
///   2. OpenRouter endpoint/catalog disk caches for OpenRouter routes.
///   3. The live models.dev pricing catalog cache (140+ providers).
///
/// Returns `None` when nothing can price the route, so callers can
/// distinguish "unknown" from "free" instead of silently guessing.
pub fn metered_pricing_for_source(source_key: &str, model: &str) -> Option<RouteCheapnessEstimate> {
    metered_pricing_for_source_with_tier(source_key, model, None)
}

/// Like [`metered_pricing_for_source`] but honoring the active service tier
/// (`/fast on` priority tier, OpenAI flex) which changes per-token rates on
/// the dual-auth providers' premium models.
pub fn metered_pricing_for_source_with_tier(
    source_key: &str,
    model: &str,
    service_tier: Option<&str>,
) -> Option<RouteCheapnessEstimate> {
    // 1. Curated static tables.
    let static_estimate = match source_key {
        "claude:api-key" => core_pricing::anthropic_api_pricing_with_tier(model, service_tier),
        "openai:api-key" => core_pricing::openai_api_pricing_with_tier(model, service_tier),
        _ => None,
    };
    if static_estimate.is_some() {
        return static_estimate;
    }

    // 2. OpenRouter's own caches carry per-endpoint pricing, which is more
    // precise than any catalog average for the route actually used.
    if source_key == "openrouter"
        && let Some(estimate) = openrouter_route_pricing(model, "auto")
    {
        return Some(estimate);
    }

    // 3. Live models.dev catalog (disk cache; refreshes in the background).
    let (cost, matched) = crate::model_pricing::lookup_with_provenance(source_key, model)?;
    // A price borrowed from other providers' listings (reseller fallback) is
    // a reasonable estimate, not the route's own published rate.
    let (confidence, note) = match matched {
        crate::model_pricing::PricingMatch::ProviderTable => {
            (RouteCostConfidence::High, "models.dev pricing catalog")
        }
        crate::model_pricing::PricingMatch::CrossProvider => (
            RouteCostConfidence::Medium,
            "models.dev pricing catalog (inferred from other providers)",
        ),
    };
    Some(RouteCheapnessEstimate::metered(
        RouteCostSource::ModelsDevCatalog,
        confidence,
        usd_to_micros(cost.input_usd_per_mtok),
        usd_to_micros(cost.output_usd_per_mtok),
        cost.cache_read_usd_per_mtok.map(usd_to_micros),
        Some(note.to_string()),
    ))
}

/// Native input counters for metered routes. Preserve the historical
/// heuristic only for transports whose accounting convention is unknown.
pub fn metered_uncached_input(source_key: &str, input: u64, read: u64, write: u64) -> u64 {
    use jcode_usage_types::InputTokenAccounting;
    InputTokenAccounting::for_native_usage(source_key, input, read, write)
        .uncached_input(input, read, write)
}

pub fn cache_write_multiplier(source_key: &str) -> f64 {
    if source_key.starts_with("claude") && super::anthropic::is_cache_ttl_1h() {
        2.0
    } else if source_key.starts_with("claude") || source_key.starts_with("openai:") {
        1.25
    } else {
        1.0
    }
}

/// Estimated USD for one request's reported token usage on a per-token route.
///
/// `source_key` uses the activity-ledger convention (`claude:api-key`,
/// `openai:api-key`, `openrouter`, `openai-compatible:<id>`). Returns `None`
/// when the route cannot be priced, so callers can show "unknown" instead of
/// a misleading `$0`.
///
/// Pass native counters, including any cache subsets in the transport's input.
pub fn metered_usage_cost_usd(
    source_key: &str,
    model: &str,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_creation: u64,
) -> Option<f64> {
    let estimate = metered_pricing_for_source(source_key, model)?;
    let per_tok = |micros: u64| micros as f64 / 1_000_000.0 / 1_000_000.0;
    let input_price = per_tok(estimate.input_price_per_mtok_micros?);
    let output_price = per_tok(estimate.output_price_per_mtok_micros?);
    let read_price = estimate
        .cache_read_price_per_mtok_micros
        .map(per_tok)
        .unwrap_or(input_price);
    let fresh = metered_uncached_input(source_key, input, cache_read, cache_creation);
    let write_multiplier = cache_write_multiplier(source_key);
    let cost = fresh as f64 * input_price
        + output as f64 * output_price
        + cache_read as f64 * read_price
        + cache_creation as f64 * input_price * write_multiplier;
    cost.is_finite().then_some(cost)
}

pub(crate) fn cheapness_for_route(
    model: &str,
    provider: &str,
    api_method: &str,
) -> Option<RouteCheapnessEstimate> {
    use jcode_provider_core::{AuthMode, AuthRoute, DualAuthProvider};

    // Dual-auth (Anthropic/OpenAI OAuth-vs-API) methods are recognized through
    // the single shared parser so pricing never disagrees with the routing
    // layer about whether a route is subscription (OAuth) or metered (API key).
    if let Some(route) = AuthRoute::parse(api_method) {
        return match (route.provider, route.mode) {
            (DualAuthProvider::Anthropic, AuthMode::Oauth) => Some(anthropic_oauth_pricing(model)),
            (DualAuthProvider::Anthropic, AuthMode::ApiKey) => {
                // Bare `api-key` only means Anthropic when the route's provider
                // label says so; otherwise fall through to the non-dual arms.
                if provider == "Anthropic" {
                    metered_pricing_for_source("claude:api-key", model)
                } else {
                    None
                }
            }
            (DualAuthProvider::OpenAI, AuthMode::ApiKey) => Some(
                metered_pricing_for_source("openai:api-key", model)
                    .unwrap_or_else(|| openai_oauth_pricing(model)),
            ),
            (DualAuthProvider::OpenAI, AuthMode::Oauth) => {
                // An "OAuth" route still bills per token when only an API key is
                // actually configured, so honor the live effective auth mode.
                if openai_effective_auth_mode() == "api-key" {
                    Some(
                        metered_pricing_for_source("openai:api-key", model)
                            .unwrap_or_else(|| openai_oauth_pricing(model)),
                    )
                } else {
                    Some(openai_oauth_pricing(model))
                }
            }
        };
    }

    if let Some(profile_id) = api_method.strip_prefix("openai-compatible:") {
        return metered_pricing_for_source(&format!("openai-compatible:{}", profile_id), model);
    }

    match api_method {
        "copilot" => Some(copilot_pricing(model)),
        "openrouter" => {
            let model_id = if model.contains('/') {
                model.to_string()
            } else if provider_for_model(model) == Some("claude") {
                format!("anthropic/{}", model)
            } else if ALL_OPENAI_MODELS.contains(&model) {
                format!("openai/{}", model)
            } else {
                model.to_string()
            };
            openrouter_route_pricing(&model_id, provider)
                .or_else(|| metered_pricing_for_source("openrouter", &model_id))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
