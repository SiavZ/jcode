// Purpose: Describe model and endpoint metadata, normalize provider pins and rank eligible routes.
// Invariants: Respect explicit provider choices, distinguish automatic routing and prefer cache-capable endpoints when available.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/cache.rs
// ├── crates/jcode-provider-openrouter/src/request.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// ├── crates/jcode-provider-openrouter/src/tests.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter/src/lib.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/profile_tests.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// ├── crates/jcode-base/src/provider/direct_profile_routes.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope_tests.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider_catalog/model_ranking.rs
// ├── crates/jcode-base/src/provider_catalog_tests.rs
// ├── crates/jcode-base/src/provider_catalog_tests/models.rs
// ├── crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_retry.rs
// ├── crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/models_catalog_parse.rs
// ├── crates/jcode-provider-openrouter-runtime/src/ollama_context.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_catalog_merge_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_input_modalities_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/model_switching.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── crates/jcode-provider-openrouter/src/cache.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// └── crates/jcode-provider-openrouter/src/tests.rs
#![deny(unsafe_code)]
pub mod request;
pub mod stream;

use serde::{Deserialize, Serialize};
use std::time::Instant;

mod cache;
pub use cache::*;

/// Default provider order for Kimi models when no local stats exist yet.
/// Ordered for practical coding use: speed first, then cache quality, then cost.
pub const KIMI_FALLBACK_PROVIDERS: &[&str] = &["Fireworks", "Moonshot AI", "Together", "DeepInfra"];

/// Known provider names for autocomplete when OpenRouter doesn't supply a list.
const KNOWN_PROVIDERS: &[&str] = &[
    "Moonshot AI",
    "OpenAI",
    "Anthropic",
    "Fireworks",
    "Together",
    "DeepInfra",
];

/// Short aliases to normalize provider input.
const PROVIDER_ALIASES: &[(&str, &str)] = &[
    ("moonshot", "Moonshot AI"),
    ("moonshotai", "Moonshot AI"),
    ("openai", "OpenAI"),
    ("anthropic", "Anthropic"),
    ("fireworks", "Fireworks"),
    ("together", "Together"),
    ("deepinfra", "DeepInfra"),
];

/// Known OpenRouter provider names for autocomplete/fallback suggestions.
pub fn known_providers() -> Vec<String> {
    KNOWN_PROVIDERS.iter().map(|p| (*p).to_string()).collect()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub context_length: Option<u64>,
    #[serde(default)]
    pub pricing: ModelPricing,
    #[serde(default)]
    pub created: Option<u64>,
    /// Declared input modalities, e.g. `["text", "image"]`. Empty when the
    /// catalog did not say, in which case callers keep their existing default
    /// rather than inferring a capability the source never claimed.
    #[serde(default)]
    pub input: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelPricing {
    #[serde(default, deserialize_with = "deserialize_optional_string_or_number")]
    pub prompt: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_string_or_number")]
    pub completion: Option<String>,
    #[serde(
        default,
        rename = "input_cache_read",
        deserialize_with = "deserialize_optional_string_or_number"
    )]
    pub input_cache_read: Option<String>,
    #[serde(
        default,
        rename = "input_cache_write",
        deserialize_with = "deserialize_optional_string_or_number"
    )]
    pub input_cache_write: Option<String>,
}

fn deserialize_optional_string_or_number<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::String(value)) => Some(value),
        Some(serde_json::Value::Number(value)) => Some(value.to_string()),
        Some(serde_json::Value::Null) | None => None,
        Some(other) => {
            return Err(serde::de::Error::custom(format!(
                "expected string, number, or null for pricing value, got {other}"
            )));
        }
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EndpointInfo {
    pub provider_name: String,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub pricing: ModelPricing,
    #[serde(default)]
    pub context_length: Option<u64>,
    #[serde(default)]
    pub max_completion_tokens: Option<u64>,
    #[serde(default)]
    pub quantization: Option<String>,
    #[serde(default)]
    pub uptime_last_30m: Option<f64>,
    #[serde(default)]
    pub latency_last_30m: Option<serde_json::Value>,
    #[serde(default)]
    pub throughput_last_30m: Option<serde_json::Value>,
    #[serde(default)]
    pub supports_implicit_caching: Option<bool>,
    #[serde(default)]
    pub status: Option<i32>,
}

impl EndpointInfo {
    fn extract_p50(value: &serde_json::Value) -> Option<f64> {
        match value {
            serde_json::Value::Number(n) => n.as_f64(),
            serde_json::Value::Object(map) => map.get("p50").and_then(|v| v.as_f64()),
            _ => None,
        }
    }

    pub fn detail_string(&self) -> String {
        let mut parts = Vec::new();
        if let Some(ref prompt) = self.pricing.prompt
            && let Ok(p) = prompt.parse::<f64>()
        {
            parts.push(format!("in ${:.2}/M", p * 1e6));
        }
        if let Some(ref completion) = self.pricing.completion
            && let Ok(c) = completion.parse::<f64>()
        {
            parts.push(format!("out ${:.2}/M", c * 1e6));
        }
        if let Some(ref cache_write) = self.pricing.input_cache_write
            && let Ok(cw) = cache_write.parse::<f64>()
            && cw > 0.0
        {
            parts.push(format!("cache write ${:.2}/M", cw * 1e6));
        }
        if let Some(ref cache_read) = self.pricing.input_cache_read
            && let Ok(cr) = cache_read.parse::<f64>()
            && cr > 0.0
        {
            parts.push(format!("cache read ${:.2}/M", cr * 1e6));
        }
        if let Some(uptime) = self.uptime_last_30m {
            parts.push(format!("{:.0}%", uptime));
        }
        if let Some(ref latency) = self.latency_last_30m
            && let Some(l) = Self::extract_p50(latency)
            && l > 0.0
        {
            parts.push(format!("{:.0}ms p50", l));
        }
        if let Some(ref tps) = self.throughput_last_30m
            && let Some(t) = Self::extract_p50(tps)
            && t > 0.0
        {
            parts.push(format!("{:.0}tps", t));
        }
        if let Some(cache) = self.supports_implicit_caching {
            parts.push(if cache { "cache on" } else { "cache off" }.to_string());
        }
        if let Some(ref q) = self.quantization
            && q != "unknown"
        {
            parts.push(q.clone());
        }
        parts.join(", ")
    }
}

#[derive(Debug, Default, Clone)]
pub struct ModelsCache {
    pub models: Vec<ModelInfo>,
    pub fetched: bool,
    pub cached_at: Option<u64>,
}

#[derive(Debug, Default, Clone)]
pub struct ModelCatalogRefreshState {
    pub in_flight: bool,
    pub last_attempt_unix: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinSource {
    Explicit,
    Observed,
}

#[derive(Debug, Clone)]
pub struct ProviderPin {
    pub model: String,
    pub provider: String,
    pub source: PinSource,
    pub allow_fallbacks: bool,
    pub last_cache_read: Option<Instant>,
}

#[derive(Debug, Clone)]
pub struct ParsedProvider {
    pub name: String,
    pub allow_fallbacks: bool,
}

pub fn normalize_provider_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let lower = trimmed.to_lowercase();
    for (alias, canonical) in PROVIDER_ALIASES {
        if lower == *alias {
            return (*canonical).to_string();
        }
    }

    for known in KNOWN_PROVIDERS {
        if known.eq_ignore_ascii_case(trimmed) {
            return (*known).to_string();
        }
    }

    let simplified: String = lower
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    for known in KNOWN_PROVIDERS {
        let known_simple: String = known
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if known_simple == simplified {
            return (*known).to_string();
        }
    }

    trimmed.to_string()
}

pub fn parse_model_spec(raw: &str) -> (String, Option<ParsedProvider>) {
    let trimmed = raw.trim();
    if let Some((model, provider)) = trimmed.rsplit_once('@') {
        let model = model.trim();
        let provider = provider.trim();
        if model.is_empty() {
            return (trimmed.to_string(), None);
        }
        if provider.is_empty() {
            return (model.to_string(), None);
        }
        // An explicit provider is a hard routing constraint. Historically only
        // the optional `!` suffix disabled fallbacks, which meant `@Novita`
        // could silently run on another backend. Keep accepting `!` for
        // backwards compatibility, but make every explicit pin strict.
        let provider = provider.trim_end_matches('!').trim();
        if provider.is_empty() {
            return (model.to_string(), None);
        }
        if provider.eq_ignore_ascii_case("auto") {
            return (model.to_string(), None);
        }
        let provider = normalize_provider_name(provider);
        return (
            model.to_string(),
            Some(ParsedProvider {
                name: provider,
                allow_fallbacks: false,
            }),
        );
    }

    (trimmed.to_string(), None)
}

#[derive(Debug, Clone)]
pub struct ProviderRouting {
    pub order: Option<Vec<String>>,
    pub allow_fallbacks: bool,
    pub sort: Option<String>,
    pub preferred_min_throughput: Option<u32>,
    pub preferred_max_latency: Option<u32>,
    pub max_price: Option<f64>,
    pub require_parameters: Option<bool>,
}

impl Default for ProviderRouting {
    fn default() -> Self {
        Self {
            order: None,
            allow_fallbacks: true,
            sort: None,
            preferred_min_throughput: None,
            preferred_max_latency: None,
            max_price: None,
            require_parameters: None,
        }
    }
}

impl ProviderRouting {
    pub fn is_empty(&self) -> bool {
        self.order.is_none()
            && self.sort.is_none()
            && self.preferred_min_throughput.is_none()
            && self.preferred_max_latency.is_none()
            && self.max_price.is_none()
            && self.require_parameters.is_none()
            && self.allow_fallbacks
    }
}

pub fn parse_provider_routing_from_env() -> ProviderRouting {
    let mut routing = ProviderRouting::default();

    if let Ok(providers) = jcode_env::var("JCODE_OPENROUTER_PROVIDER") {
        let order: Vec<String> = providers
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !order.is_empty() {
            routing.order = Some(order);
        }
    }

    if jcode_env::var("JCODE_OPENROUTER_NO_FALLBACK").is_ok() {
        routing.allow_fallbacks = false;
    }

    routing
}

pub fn is_kimi_model(model: &str) -> bool {
    let lower = model.to_lowercase();
    lower.contains("moonshotai/")
        || lower.contains("kimi-k2")
        || lower.contains("kimi-k2.5")
        || lower.contains("kimi-k3")
}

pub fn rank_providers_from_endpoints(endpoints: &[EndpointInfo]) -> Vec<String> {
    if endpoints.is_empty() {
        return Vec::new();
    }

    let cache_available = endpoints.iter().any(|e| {
        e.supports_implicit_caching == Some(true)
            || e.pricing
                .input_cache_read
                .as_deref()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0)
                > 0.0
    });

    let mut candidates: Vec<&EndpointInfo> =
        endpoints.iter().filter(|e| e.status != Some(1)).collect();

    if cache_available {
        let cache_candidates: Vec<&EndpointInfo> = candidates
            .iter()
            .filter(|e| {
                e.supports_implicit_caching == Some(true)
                    || e.pricing
                        .input_cache_read
                        .as_deref()
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(0.0)
                        > 0.0
            })
            .copied()
            .collect();
        if !cache_candidates.is_empty() {
            candidates = cache_candidates;
        }
    }

    if candidates.is_empty() {
        return Vec::new();
    }

    let mut scored: Vec<(f64, &str)> = candidates
        .iter()
        .map(|e| {
            let throughput = e
                .throughput_last_30m
                .as_ref()
                .and_then(EndpointInfo::extract_p50)
                .unwrap_or(0.0);
            let uptime = e.uptime_last_30m.unwrap_or(0.0) / 100.0;
            let cost = e
                .pricing
                .prompt
                .as_deref()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0);
            let cost_score = if cost > 0.0 {
                1.0 / (1.0 + cost * 1e6)
            } else {
                0.5
            };

            let score = 0.50 * throughput.min(200.0) / 200.0 + 0.30 * uptime + 0.20 * cost_score;

            (score, e.provider_name.as_str())
        })
        .collect();

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .map(|(_, name)| name.to_string())
        .collect()
}

#[cfg(test)]
mod tests;
