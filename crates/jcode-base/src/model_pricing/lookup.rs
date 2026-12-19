// Purpose: Resolve a model rate and identify whether it came from the provider or a reseller fallback.
// Invariants: Prefer exact tables, exclude local profiles and distinguish missing cache rates from zero.
// Outbound module/file tree:
// crates/jcode-base/src/model_pricing/lookup.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/model_pricing.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── external: std [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/model_pricing/lookup.rs
// ├── crates/jcode-base/src/model_pricing.rs
// ├── crates/jcode-base/src/model_pricing/parsing_tests.rs
// └── crates/jcode-base/src/model_pricing/tests.rs
use super::*;

/// Translate a jcode provider key (runtime key, activity source key, or
/// compatible-profile id) to the models.dev provider id.
pub fn models_dev_provider_id(jcode_provider: &str) -> Option<&'static str> {
    let key = jcode_provider
        .trim()
        .strip_prefix("openai-compatible:")
        .unwrap_or_else(|| jcode_provider.trim());
    Some(match key {
        "anthropic" | "claude" | "claude:api-key" | "anthropic-api" => "anthropic",
        "openai" | "openai:api-key" | "openai-api" => "openai",
        "openrouter" => "openrouter",
        "opencode" => "opencode",
        "opencode-go" => "opencode-go",
        "deepseek" => "deepseek",
        "moonshotai" => "moonshotai",
        "kimi" => "kimi-for-coding",
        "zai" => "zai",
        "cerebras" => "cerebras",
        "groq" => "groq",
        "mistral" => "mistral",
        "xai" => "xai",
        "minimax" => "minimax",
        "togetherai" => "togetherai",
        "fireworks" => "fireworks-ai",
        "deepinfra" => "deepinfra",
        "perplexity" => "perplexity",
        "nebius" => "nebius",
        "scaleway" => "scaleway",
        "stackit" => "stackit",
        "huggingface" => "huggingface",
        "baseten" => "baseten",
        "chutes" => "chutes",
        "nvidia-nim" => "nvidia",
        "302ai" => "302ai",
        "cortecs" => "cortecs",
        "alibaba-coding-plan" => "alibaba",
        "bedrock" => "amazon-bedrock",
        "azure-openai" | "azure" => "azure",
        "gemini" | "gemini-api" => "google",
        _ => return None,
    })
}

/// Strip jcode-local suffixes/prefixes a model id may carry before catalog
/// lookup (`[1m]` long-context alias, `provider/` prefixes for OpenRouter ids).
fn normalize_model_id(model: &str) -> &str {
    let model = jcode_provider_core::model_id::strip_long_context_suffix(model).trim();
    model
        .rsplit_once('@')
        .map_or(model, |(bare, _)| bare.trim())
}

/// Look up live pricing for `model` under a jcode provider key. Returns `None`
/// when the catalog has no entry; never blocks on the network. Schedules a
/// background refresh when the disk cache is missing or stale.
pub fn lookup(jcode_provider: &str, model: &str) -> Option<ModelCost> {
    lookup_with_provenance(jcode_provider, model).map(|(cost, _)| cost)
}

/// Where a [`lookup_with_provenance`] price came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PricingMatch {
    /// The provider's own models.dev table listed the model.
    ProviderTable,
    /// Inferred from other providers' listings of the same model id (reseller
    /// fallback). Plausible but not authoritative for this route.
    CrossProvider,
}

/// Like [`lookup`], but also reports whether the price came from the
/// provider's own table or from the cross-provider reseller fallback.
pub fn lookup_with_provenance(
    jcode_provider: &str,
    model: &str,
) -> Option<(ModelCost, PricingMatch)> {
    let is_openai_compatible = jcode_provider.trim().starts_with("openai-compatible:");
    let cache = ensure_cache_fresh()?;
    let mapped_provider = models_dev_provider_id(jcode_provider);
    if let Some(provider_id) = mapped_provider
        && let Some(models) = cache.providers.get(provider_id)
    {
        let model = normalize_model_id(model);
        if let Some(cost) = models.get(model) {
            return Some((*cost, PricingMatch::ProviderTable));
        }
        // OpenRouter-style ids (`anthropic/claude-...`) may reach here with the
        // provider prefix still attached; retry on the bare model name.
        if let Some((_, bare)) = model.rsplit_once('/')
            && let Some(cost) = models.get(bare)
        {
            return Some((*cost, PricingMatch::ProviderTable));
        }
    }
    // Reseller/aggregator keys that models.dev does not list as a provider at
    // all (`openai-compatible:kilocode`, ...) still serve vendor models under
    // vendor ids. Match the same id across the other providers' tables instead
    // of assuming unpriced. A profile that *does* have a models.dev mapping
    // keeps its own table as the authority: a model missing there is left
    // unpriced rather than billed at an unrelated provider's rate. First-party
    // providers never take this path either, and neither do local/keyless
    // endpoints (Ollama, LM Studio, localhost profiles): they serve vendor
    // model ids for free, so borrowing a hosted price would invent spend.
    if is_openai_compatible
        && mapped_provider.is_none()
        && !openai_compatible_profile_is_local(jcode_provider)
    {
        return cross_provider_lookup(&cache, model)
            .map(|cost| (cost, PricingMatch::CrossProvider));
    }
    None
}

/// True when an `openai-compatible:<id>` profile runs locally or without an
/// API key, so its traffic is not billed at hosted rates. Unknown ids (not a
/// built-in profile and not a configured `[providers.<id>]`) are treated as
/// hosted resellers.
fn openai_compatible_profile_is_local(jcode_provider: &str) -> bool {
    let Some(id) = jcode_provider
        .trim()
        .strip_prefix("openai-compatible:")
        .map(str::trim)
    else {
        return false;
    };
    if let Some(profile) = crate::provider_catalog::openai_compatible_profile_by_id(id) {
        return !profile.requires_api_key || api_base_is_local(profile.api_base);
    }
    if let Some(named) = crate::config::config().providers.get(id) {
        return api_base_is_local(&named.base_url)
            || named.requires_api_key == Some(false)
            || named.auth == crate::config::NamedProviderAuth::None;
    }
    false
}

/// Loopback, private-network, link-local, and `.local`/`.lan` hosts.
pub(super) fn api_base_is_local(api_base: &str) -> bool {
    let Ok(url) = url::Url::parse(api_base.trim()) else {
        return false;
    };
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        Some(url::Host::Domain(host)) => {
            let host = host.to_ascii_lowercase();
            host == "localhost"
                || host.ends_with(".localhost")
                || host.ends_with(".local")
                || host.ends_with(".lan")
                || host == "host.docker.internal"
        }
        None => false,
    }
}

/// Match `model` (normalized, then bare after a `vendor/` split) against
/// every provider table in the catalog. Exact id matches win over bare-name
/// matches; among matches the modal (most common) price wins, with the
/// lexicographically-first provider id as deterministic tie-break.
fn cross_provider_lookup(cache: &PricingCache, model: &str) -> Option<ModelCost> {
    let normalized = normalize_model_id(model);
    let bare = normalized
        .rsplit_once('/')
        .map_or(normalized, |(_, bare)| bare.trim());
    let mut exact: Vec<(&str, ModelCost)> = Vec::new();
    let mut bare_named: Vec<(&str, ModelCost)> = Vec::new();
    for (provider_id, models) in &cache.providers {
        if let Some(cost) = models.get(normalized) {
            exact.push((provider_id.as_str(), *cost));
        } else if let Some(cost) = models.get(bare) {
            bare_named.push((provider_id.as_str(), *cost));
        }
    }
    exact.sort_unstable_by(|a, b| a.0.cmp(b.0));
    bare_named.sort_unstable_by(|a, b| a.0.cmp(b.0));
    let candidates = if exact.is_empty() {
        &bare_named
    } else {
        &exact
    };
    modal_pricing(candidates)
}

/// Most common price among candidates; price ties resolve to the first
/// candidate in the (provider-sorted) list so repeated lookups agree.
fn modal_pricing(candidates: &[(&str, ModelCost)]) -> Option<ModelCost> {
    let mut counts: HashMap<[u64; 4], usize> = HashMap::new();
    for (_, cost) in candidates {
        *counts.entry(cost_key(cost)).or_default() += 1;
    }
    let max_count = counts.values().copied().max()?;
    candidates
        .iter()
        .find(|(_, cost)| counts.get(&cost_key(cost)) == Some(&max_count))
        .map(|(_, cost)| *cost)
}

/// Key a price for modal counting. `None` cache rates get a distinct
/// sentinel: a missing cache rate is not the same listing as an explicitly
/// free one, and merging them would let a missing/zero rate outvote a paid
/// cache majority.
fn cost_key(cost: &ModelCost) -> [u64; 4] {
    const MISSING: u64 = u64::MAX;
    [
        cost.input_usd_per_mtok.to_bits(),
        cost.output_usd_per_mtok.to_bits(),
        cost.cache_read_usd_per_mtok.map_or(MISSING, f64::to_bits),
        cost.cache_write_usd_per_mtok.map_or(MISSING, f64::to_bits),
    ]
}
