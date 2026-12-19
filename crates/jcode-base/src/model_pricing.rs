// Purpose: Load and refresh shared models.dev prices for cost estimates.
// Invariants: Scope memory to the cache path, coalesce refreshes and keep prior prices when parsing fails.
// Outbound module/file tree:
// crates/jcode-base/src/model_pricing.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/model_pricing/lookup.rs
// ├── crates/jcode-base/src/model_pricing/parsing_tests.rs
// ├── crates/jcode-base/src/model_pricing/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── external: anyhow [runtime]
// ├── external: models.dev [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/model_pricing.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/model_pricing/lookup.rs
// ├── crates/jcode-base/src/model_pricing/parsing_tests.rs
// ├── crates/jcode-base/src/model_pricing/tests.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// └── crates/jcode-base/src/provider/pricing/tests.rs
//! Live model pricing catalog backed by <https://models.dev>.
//!
//! jcode's static pricing tables (`jcode_provider_core::pricing`) only cover
//! first-party Anthropic/OpenAI models and go stale whenever a provider ships
//! new models or changes prices. models.dev publishes a free, no-auth JSON
//! catalog (`https://models.dev/api.json`) with per-model `input`/`output`/
//! `cache_read`/`cache_write` USD prices per million tokens across 140+
//! providers, including every OpenAI-compatible profile jcode ships.
//!
//! This module mirrors the OpenRouter catalog pattern:
//!   - a 24h disk cache under `~/.jcode/cache/models_dev_pricing.json`,
//!   - synchronous lookups that never block on the network,
//!   - a background refresh scheduled on cache miss/staleness.
//!
//! Lookup order for callers is curated static table first (exact, reviewed),
//! then this catalog, then provider-specific sources (OpenRouter endpoints),
//! and only then a generic fallback. `openai-compatible:` profiles that
//! models.dev does not list as a provider (resellers/aggregators such as
//! `kilocode`) additionally fall back to a cross-provider match of the same
//! model id: they bill the vendor's tokens, so vendor pricing seen under
//! another provider id is the price that applies.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const API_URL: &str = "https://models.dev/api.json";
const CACHE_FILE: &str = "models_dev_pricing.json";
const CACHE_TTL_SECS: u64 = 24 * 60 * 60;
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// Per-model USD prices per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ModelCost {
    pub input_usd_per_mtok: f64,
    pub output_usd_per_mtok: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_usd_per_mtok: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_usd_per_mtok: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PricingCache {
    cached_at_unix_secs: u64,
    /// provider id -> model id -> cost. Provider ids are models.dev ids
    /// (e.g. `anthropic`, `openai`, `deepseek`, `moonshotai`).
    providers: HashMap<String, HashMap<String, ModelCost>>,
}

/// In-memory pricing cache keyed by the on-disk cache path it was loaded
/// from, so changing `JCODE_HOME` (tests, multi-home setups) never serves
/// pricing that belongs to a different home directory.
///
/// Held behind an `Arc` so per-route pricing lookups share one parsed catalog
/// instead of deep-cloning the multi-thousand-model map on every call (that
/// clone dominated server CPU during client connect bursts).
static MEMORY_CACHE: Mutex<Option<(PathBuf, Arc<PricingCache>)>> = Mutex::new(None);
static REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

fn cache_path() -> PathBuf {
    crate::storage::jcode_dir()
        .unwrap_or_else(|_| PathBuf::from(".").join(".jcode"))
        .join("cache")
        .join(CACHE_FILE)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_cache() -> Option<Arc<PricingCache>> {
    let path = cache_path();
    {
        let memory = MEMORY_CACHE.lock().ok()?;
        if let Some((cached_path, cache)) = memory.as_ref()
            && cached_path == &path
        {
            return Some(Arc::clone(cache));
        }
    }
    let cache: PricingCache = crate::storage::read_json(&path).ok()?;
    let cache = Arc::new(cache);
    if let Ok(mut memory) = MEMORY_CACHE.lock() {
        *memory = Some((path, Arc::clone(&cache)));
    }
    Some(cache)
}

fn save_cache(cache: PricingCache) -> Arc<PricingCache> {
    let path = cache_path();
    let cache = Arc::new(cache);
    if let Ok(mut memory) = MEMORY_CACHE.lock() {
        *memory = Some((path.clone(), Arc::clone(&cache)));
    }
    let _ = crate::storage::write_json(&path, cache.as_ref());
    cache
}

mod lookup;
#[cfg(test)]
use lookup::api_base_is_local;
pub use lookup::{PricingMatch, lookup, lookup_with_provenance, models_dev_provider_id};

/// Return the freshest cache available, scheduling a refresh if needed.
fn ensure_cache_fresh() -> Option<Arc<PricingCache>> {
    let cache = load_cache();
    let stale = cache
        .as_ref()
        .map(|c| now_unix_secs().saturating_sub(c.cached_at_unix_secs) >= CACHE_TTL_SECS)
        .unwrap_or(true);
    if stale {
        schedule_refresh();
    }
    cache
}

/// Spawn one background refresh at a time. Safe to call from sync contexts;
/// uses a thread + ad-hoc runtime when no Tokio runtime is active.
pub fn schedule_refresh() {
    // Keep tests hermetic: never hit the network from test builds (the
    // `test-support` feature also covers downstream crates' test targets via
    // feature unification), and let users opt out entirely.
    // JCODE_FORCE_PRICING_REFRESH=1 re-enables the fetch for manual e2e checks
    // (e.g. `cargo run --example pricing_e2e_check`, which builds with
    // test-support unified in).
    let forced = jcode_env::var_os("JCODE_FORCE_PRICING_REFRESH").is_some();
    if !forced
        && (cfg!(any(test, feature = "test-support"))
            || jcode_env::var_os("JCODE_DISABLE_PRICING_REFRESH").is_some())
    {
        return;
    }
    if REFRESH_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return;
    }
    let work = || async {
        if let Err(e) = refresh_now().await {
            crate::logging::warn(&format!("models.dev pricing refresh failed: {e:#}"));
        }
        REFRESH_IN_FLIGHT.store(false, Ordering::SeqCst);
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(work());
    } else {
        std::thread::spawn(move || {
            if let Ok(runtime) = tokio::runtime::Runtime::new() {
                runtime.block_on(work());
            } else {
                REFRESH_IN_FLIGHT.store(false, Ordering::SeqCst);
            }
        });
    }
}

/// Fetch the catalog and persist the parsed cache.
async fn refresh_now() -> anyhow::Result<()> {
    let client = crate::provider::shared_http_client();
    let response = client
        .get(API_URL)
        .header("Accept", "application/json")
        .timeout(HTTP_TIMEOUT)
        .send()
        .await?;
    if !response.status().is_success() {
        anyhow::bail!("HTTP {}", response.status());
    }
    let body = response.text().await?;
    let cache = parse_api_response(&body)?;
    let cache = save_cache(cache);
    crate::logging::info(&format!(
        "models.dev pricing refreshed: {} providers, {} priced models",
        cache.providers.len(),
        cache.providers.values().map(HashMap::len).sum::<usize>()
    ));
    Ok(())
}

fn parse_api_response(body: &str) -> anyhow::Result<PricingCache> {
    // The catalog contains much more than prices (capabilities, limits,
    // modalities, documentation, ...). Building a Value tree for all of it
    // leaves tens of MiB of freed nodes resident in allocator arenas after
    // a refresh. Borrow the provider/model envelopes and deserialize only
    // the fields we retain. RawValue still validates the skipped JSON.
    use serde_json::value::RawValue;

    #[derive(Deserialize)]
    struct ProviderPrices<'a> {
        #[serde(borrow)]
        models: Option<&'a RawValue>,
    }

    #[derive(Deserialize)]
    struct ModelPrice<'a> {
        #[serde(borrow)]
        cost: Option<&'a RawValue>,
    }

    #[derive(Deserialize)]
    struct PriceFields<'a> {
        #[serde(borrow)]
        input: Option<&'a RawValue>,
        #[serde(borrow)]
        output: Option<&'a RawValue>,
        #[serde(borrow)]
        cache_read: Option<&'a RawValue>,
        #[serde(borrow)]
        cache_write: Option<&'a RawValue>,
    }

    fn number(raw: Option<&RawValue>) -> Option<f64> {
        match serde_json::from_str(raw?.get()) {
            Ok(value) => Some(value),
            // Catalog fields with a nonnumeric type are intentionally absent,
            // matching the previous Value::as_f64 projection.
            Err(error) if error.is_data() => None,
            Err(error) => {
                crate::logging::debug(&format!("Cannot decode pricing numeric field: {error}"));
                None
            }
        }
    }

    let top: HashMap<String, &RawValue> = serde_json::from_str(body)?;

    let mut providers: HashMap<String, HashMap<String, ModelCost>> = HashMap::new();
    for (provider_id, provider) in top {
        let Ok(ProviderPrices {
            models: Some(models),
        }) = serde_json::from_str(provider.get())
        else {
            continue;
        };
        let Ok(models) = serde_json::from_str::<HashMap<String, &RawValue>>(models.get()) else {
            continue;
        };
        let mut parsed_models = HashMap::new();
        for (model_id, model) in models {
            let Ok(ModelPrice { cost: Some(cost) }) = serde_json::from_str(model.get()) else {
                continue;
            };
            let Ok(cost) = serde_json::from_str::<PriceFields<'_>>(cost.get()) else {
                continue;
            };
            let (Some(input), Some(output)) = (number(cost.input), number(cost.output)) else {
                continue;
            };
            parsed_models.insert(
                model_id,
                ModelCost {
                    input_usd_per_mtok: input,
                    output_usd_per_mtok: output,
                    cache_read_usd_per_mtok: number(cost.cache_read),
                    cache_write_usd_per_mtok: number(cost.cache_write),
                },
            );
        }
        if !parsed_models.is_empty() {
            providers.insert(provider_id, parsed_models);
        }
    }

    if providers.is_empty() {
        anyhow::bail!("no priced models in models.dev response");
    }
    Ok(PricingCache {
        cached_at_unix_secs: now_unix_secs(),
        providers,
    })
}

#[cfg(test)]
pub(crate) fn save_test_cache(entries: &[(&str, &str, ModelCost)]) {
    let mut providers: HashMap<String, HashMap<String, ModelCost>> = HashMap::new();
    for (provider, model, cost) in entries {
        providers
            .entry((*provider).to_string())
            .or_default()
            .insert((*model).to_string(), *cost);
    }
    save_cache(PricingCache {
        cached_at_unix_secs: now_unix_secs(),
        providers,
    });
}

#[cfg(test)]
pub(crate) fn clear_memory_cache_for_tests() {
    if let Ok(mut memory) = MEMORY_CACHE.lock() {
        *memory = None;
    }
}

#[cfg(test)]
mod parsing_tests;
#[cfg(test)]
mod tests;
