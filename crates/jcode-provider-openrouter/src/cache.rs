// Purpose: Read and write namespaced model and endpoint snapshots and index plausible release timestamps.
// Invariants: Key memory entries by path and modification time, check freshness on reuse and expose age separately for public endpoint reads.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/cache.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter/src/cache.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// └── crates/jcode-provider-openrouter/src/tests.rs
use super::{EndpointInfo, ModelInfo, ModelPricing};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

const CACHE_TTL_SECS: u64 = 24 * 60 * 60;
const ENDPOINTS_CACHE_TTL_SECS: u64 = 60 * 60;
const DEFAULT_CACHE_NAMESPACE: &str = "openrouter";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskCache {
    pub cached_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_api_base: Option<String>,
    pub models: Vec<ModelInfo>,
}

#[derive(Debug, Clone)]
struct DiskCacheMemoEntry {
    modified_at: Option<SystemTime>,
    cache: Option<DiskCache>,
}

static DISK_CACHE_MEMO: LazyLock<Mutex<HashMap<PathBuf, DiskCacheMemoEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EndpointsDiskCache {
    cached_at: u64,
    endpoints: Vec<EndpointInfo>,
}

#[derive(Debug, Clone)]
struct EndpointsDiskCacheMemoEntry {
    modified_at: Option<SystemTime>,
    cache: Option<EndpointsDiskCache>,
}

static ENDPOINTS_DISK_CACHE_MEMO: LazyLock<Mutex<HashMap<PathBuf, EndpointsDiskCacheMemoEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn current_unix_secs() -> Option<u64> {
    match SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => Some(duration.as_secs()),
        Err(error) => {
            jcode_logging::warn(&format!(
                "OpenRouter cache clock before Unix epoch: {error}"
            ));
            None
        }
    }
}

fn sanitize_cache_namespace(raw: &str) -> String {
    let sanitized: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if sanitized.is_empty() {
        DEFAULT_CACHE_NAMESPACE.to_string()
    } else {
        sanitized
    }
}

fn configured_cache_namespace() -> String {
    match jcode_env::var("JCODE_OPENROUTER_CACHE_NAMESPACE") {
        Ok(raw) => sanitize_cache_namespace(&raw),
        Err(std::env::VarError::NotPresent) => DEFAULT_CACHE_NAMESPACE.to_owned(),
        Err(std::env::VarError::NotUnicode(_)) => {
            jcode_logging::warn("Ignoring non-Unicode OpenRouter cache namespace");
            DEFAULT_CACHE_NAMESPACE.to_owned()
        }
    }
}

fn cache_path_for_namespace(namespace: &str) -> PathBuf {
    let namespace = sanitize_cache_namespace(namespace);
    jcode_cache_dir().join(format!("{}_models.json", namespace))
}

fn jcode_cache_dir() -> PathBuf {
    jcode_storage::jcode_dir()
        .unwrap_or_else(|_| PathBuf::from(".jcode"))
        .join("cache")
}

fn cache_path() -> PathBuf {
    cache_path_for_namespace(&configured_cache_namespace())
}

fn disk_cache_modified_at(path: &Path) -> Option<SystemTime> {
    match std::fs::metadata(path).and_then(|metadata| metadata.modified()) {
        Ok(time) => Some(time),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            jcode_logging::debug(&format!("OpenRouter cache timestamp unavailable: {error}"));
            None
        }
    }
}

fn read_snapshot<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            jcode_logging::debug(&format!("Could not read OpenRouter cache: {error}"));
            return None;
        }
    };
    match serde_json::from_str(&content) {
        Ok(snapshot) => Some(snapshot),
        Err(error) => {
            jcode_logging::warn(&format!(
                "Invalid OpenRouter cache at line {}, column {}",
                error.line(),
                error.column()
            ));
            None
        }
    }
}

fn write_snapshot(path: &Path, snapshot: &impl Serialize) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string(snapshot)?)
}

fn fresh_disk_cache(cache: Option<DiskCache>) -> Option<DiskCache> {
    let now = current_unix_secs()?;
    let cache = cache?;
    if now.saturating_sub(cache.cached_at) < CACHE_TTL_SECS {
        Some(cache)
    } else {
        None
    }
}

fn load_disk_cache_entry_from_path(path: PathBuf) -> Option<DiskCache> {
    let modified_at = disk_cache_modified_at(&path);

    if let Ok(memo) = DISK_CACHE_MEMO.lock()
        && let Some(entry) = memo.get(&path)
        && entry.modified_at == modified_at
    {
        return fresh_disk_cache(entry.cache.clone());
    }

    let loaded = read_snapshot::<DiskCache>(&path);

    if let Ok(mut memo) = DISK_CACHE_MEMO.lock() {
        memo.insert(
            path,
            DiskCacheMemoEntry {
                modified_at,
                cache: loaded.clone(),
            },
        );
    }

    fresh_disk_cache(loaded)
}

pub fn load_disk_cache_entry() -> Option<DiskCache> {
    load_disk_cache_entry_from_path(cache_path())
}

pub fn load_disk_cache_entry_for_namespace(namespace: &str) -> Option<DiskCache> {
    load_disk_cache_entry_from_path(cache_path_for_namespace(namespace))
}

pub fn load_disk_cache() -> Option<Vec<ModelInfo>> {
    load_disk_cache_entry().map(|cache| cache.models)
}

pub fn load_model_pricing_disk_cache_public(model_id: &str) -> Option<ModelPricing> {
    load_disk_cache()?
        .into_iter()
        .find(|model| model.id == model_id)
        .map(|model| model.pricing)
}

pub type ModelTimestampIndex = HashMap<String, u64>;

pub fn model_created_timestamp(model_id: &str) -> Option<u64> {
    let timestamps = load_model_timestamp_index();
    model_created_timestamp_from_index(model_id, &timestamps)
}

pub fn model_created_timestamp_from_index(
    model_id: &str,
    timestamps: &ModelTimestampIndex,
) -> Option<u64> {
    if let Some(ts) = timestamps.get(model_id).copied() {
        return Some(ts);
    }

    let candidates = openrouter_id_candidates(model_id);
    for candidate in &candidates {
        if let Some(ts) = timestamps.get(candidate).copied() {
            return Some(ts);
        }
    }

    None
}

fn openrouter_id_candidates(model: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    if model.starts_with("claude-") || model.starts_with("claude_") {
        candidates.push(format!("anthropic/{}", model));
        if let Some(pos) = model.rfind('-') {
            let mut dotted = model.to_string();
            dotted.replace_range(pos..pos + 1, ".");
            candidates.push(format!("anthropic/{}", dotted));
        }
    } else if model.starts_with("gpt-")
        || model.starts_with("codex-")
        || model.starts_with("o1")
        || model.starts_with("o3")
        || model.starts_with("o4")
    {
        candidates.push(format!("openai/{}", model));
    }
    candidates
}

pub fn load_model_timestamp_index() -> ModelTimestampIndex {
    all_model_timestamps().into_iter().collect()
}

pub fn all_model_timestamps() -> Vec<(String, u64)> {
    load_disk_cache_entry()
        .into_iter()
        .flat_map(|cache| cache.models)
        .filter_map(|m| normalize_model_created_timestamp(m.created).map(|t| (m.id, t)))
        .collect()
}

pub(super) fn normalize_model_created_timestamp(created: Option<u64>) -> Option<u64> {
    let ts = created?;
    // Model providers occasionally return malformed `created` values. Avoid
    // rendering obviously bogus dates such as "Apr 1993" in the model picker.
    const FIRST_PLAUSIBLE_MODEL_RELEASE_SECS: u64 = 1_577_836_800; // 2020-01-01
    const ONE_YEAR_SECS: u64 = 365 * 24 * 60 * 60;
    let now_plus_slack = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().saturating_add(ONE_YEAR_SECS))
        .unwrap_or(u64::MAX);

    (FIRST_PLAUSIBLE_MODEL_RELEASE_SECS..=now_plus_slack)
        .contains(&ts)
        .then_some(ts)
}

pub fn save_disk_cache(models: &[ModelInfo]) {
    save_disk_cache_with_source(models, None);
}

pub fn save_disk_cache_with_source(models: &[ModelInfo], source_api_base: Option<&str>) {
    save_disk_cache_with_source_to_path(cache_path(), models, source_api_base);
}

pub fn save_disk_cache_with_source_for_namespace(
    namespace: &str,
    models: &[ModelInfo],
    source_api_base: Option<&str>,
) {
    save_disk_cache_with_source_to_path(
        cache_path_for_namespace(namespace),
        models,
        source_api_base,
    );
}

fn save_disk_cache_with_source_to_path(
    path: PathBuf,
    models: &[ModelInfo],
    source_api_base: Option<&str>,
) {
    let cache = DiskCache {
        cached_at: current_unix_secs().unwrap_or(0),
        source_api_base: source_api_base.map(ToString::to_string),
        models: models.to_vec(),
    };

    if let Err(error) = write_snapshot(&path, &cache) {
        jcode_logging::warn(&format!("Could not save OpenRouter cache: {error}"));
    }

    if let Ok(mut memo) = DISK_CACHE_MEMO.lock() {
        memo.insert(
            path.clone(),
            DiskCacheMemoEntry {
                modified_at: disk_cache_modified_at(&path),
                cache: Some(cache),
            },
        );
    }
}

fn endpoints_cache_path(model: &str) -> PathBuf {
    let safe_name = model.replace('/', "__");
    let namespace = configured_cache_namespace();
    jcode_cache_dir().join(format!("{}_endpoints_{}.json", namespace, safe_name))
}

fn load_endpoints_snapshot(model: &str) -> Option<EndpointsDiskCache> {
    let path = endpoints_cache_path(model);
    let modified_at = disk_cache_modified_at(&path);
    if let Ok(memo) = ENDPOINTS_DISK_CACHE_MEMO.lock()
        && let Some(entry) = memo.get(&path)
        && entry.modified_at == modified_at
    {
        entry.cache.clone()
    } else {
        let loaded = read_snapshot::<EndpointsDiskCache>(&path);
        if let Ok(mut memo) = ENDPOINTS_DISK_CACHE_MEMO.lock() {
            memo.insert(
                path.clone(),
                EndpointsDiskCacheMemoEntry {
                    modified_at,
                    cache: loaded.clone(),
                },
            );
        }
        loaded
    }
}

pub fn load_endpoints_disk_cache_public(model: &str) -> Option<(Vec<EndpointInfo>, u64)> {
    let cache = load_endpoints_snapshot(model)?;
    if cache.endpoints.is_empty() {
        return None;
    }
    let age = current_unix_secs()?.saturating_sub(cache.cached_at);
    Some((cache.endpoints, age))
}

pub fn load_endpoints_disk_cache(model: &str) -> Option<Vec<EndpointInfo>> {
    let cache = load_endpoints_snapshot(model)?;
    let now = current_unix_secs()?;
    if now.checked_sub(cache.cached_at)? < ENDPOINTS_CACHE_TTL_SECS {
        Some(cache.endpoints)
    } else {
        None
    }
}

pub fn save_endpoints_disk_cache(model: &str, endpoints: &[EndpointInfo]) {
    let path = endpoints_cache_path(model);
    let cache = EndpointsDiskCache {
        cached_at: current_unix_secs().unwrap_or(0),
        endpoints: endpoints.to_vec(),
    };
    if let Err(error) = write_snapshot(&path, &cache) {
        jcode_logging::warn(&format!("Could not save OpenRouter cache: {error}"));
    }

    if let Ok(mut memo) = ENDPOINTS_DISK_CACHE_MEMO.lock() {
        memo.insert(
            path.clone(),
            EndpointsDiskCacheMemoEntry {
                modified_at: disk_cache_modified_at(&path),
                cache: Some(cache),
            },
        );
    }
}
