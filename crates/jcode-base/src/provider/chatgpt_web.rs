// Purpose: Serialize private browser discovery, cache the latest successful model observation and resolve route efforts.
// Invariants: A failed refresh annotates the previous successful snapshot. Discovery sends no prompts and disabled sessions expose no models.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web/catalog.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance/process.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/catalog_refresh.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_catalog_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_reasoning.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/browser_catalog_refresh.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_notification.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_review.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/tests/chatgpt_web_live.rs
// ├── crates/jcode-tui/src/tui/app/helpers/chatgpt_web_efforts.rs
// └── src/cli/commands/browser.rs
//! ChatGPT browser model catalog. Discovery never sends a message.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

static SESSION_LOCK: LazyLock<Arc<tokio::sync::Mutex<()>>> =
    LazyLock::new(|| Arc::new(tokio::sync::Mutex::new(())));

/// Serialize discovery and whole browser turns within this process. Refresh
/// already takes this non-reentrant lock, so refresh before taking a turn guard.
pub async fn lock_session() -> tokio::sync::OwnedMutexGuard<()> {
    SESSION_LOCK.clone().lock_owned().await
}

pub use super::chatgpt_web_instance::UI_SCRIPT;

mod catalog;
#[cfg(test)]
use catalog::now_secs;
pub use catalog::{ChatGptWebModel, ChatGptWebReasoningOption, accepted_upstream_models_for_label};
use catalog::{Snapshot, parse_catalog, parse_discovery, reasoning_value};

/// Context window for a route at the given jcode effort: the window of the
/// exact model that effort runs on, else the route's own.
pub fn context_tokens(model: &str, effort: Option<&str>) -> Option<usize> {
    let options = cached_reasoning_options(model);
    effort
        .and_then(|effort| options.iter().find(|o| o.value == effort))
        .or_else(|| options.iter().find(|o| o.value == "medium"))
        .or_else(|| (options.len() == 1).then(|| &options[0]))
        .and_then(|o| o.context_tokens)
        .or_else(|| find_model(model).and_then(|m| m.context_tokens))
}

/// The exact ChatGPT model slug and thinking level for a route and jcode
/// effort, when the route came from the account catalog.
pub fn request_route(model: &str, effort: Option<&str>) -> Option<(String, Option<String>)> {
    let options = cached_reasoning_options(model);
    let option = match effort {
        Some(effort) => options.iter().find(|o| o.available && o.value == effort),
        None => None,
    }
    .or_else(|| options.iter().find(|o| o.available && o.value == "medium"))
    .or_else(|| options.iter().find(|o| o.available))?;
    let upstream = option.upstream.as_deref()?;
    let (slug, effort) = match upstream.split_once(':') {
        Some((slug, effort)) => (slug, Some(effort.to_string())),
        None => (upstream, None),
    };
    Some((slug.to_string(), effort))
}

/// Availability is the last successful picker observation. Age, restarts and
/// failed refreshes never hide it: a transient discovery failure must not make
/// the routes unselectable, and each turn verifies selection in the live page.
fn snapshot_models(snapshot: &Snapshot) -> Vec<ChatGptWebModel> {
    if snapshot.version != 1 {
        return Vec::new();
    }
    let note = snapshot
        .last_refresh_error
        .as_deref()
        .map(|error| format!("last refresh failed: {error}"));
    snapshot
        .models
        .iter()
        .filter(|model| {
            jcode_provider_core::normalize_chatgpt_web_model_label(&model.label).as_deref()
                == Some(model.model.as_str())
        })
        .cloned()
        .map(|mut model| {
            // Never trust mappings persisted by another build or edited cache file.
            model.expected_upstream_models = accepted_upstream_models_for_label(&model.label);
            if let Some(note) = &note {
                model.detail = if model.detail.is_empty() {
                    note.clone()
                } else {
                    format!("{} · {note}", model.detail)
                };
            }
            model
        })
        .collect()
}

/// One short line for model-picker details.
fn refresh_error_summary(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(200) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

const CACHE_FILE: &str = "chatgpt_web_model_catalog_cache.json";

#[derive(Default)]
struct Cache {
    path: Option<std::path::PathBuf>,
    snapshot: Snapshot,
}

static CACHE: LazyLock<std::sync::Mutex<Cache>> = LazyLock::new(Default::default);

fn cache_path() -> Result<std::path::PathBuf> {
    Ok(crate::storage::jcode_dir()?.join(CACHE_FILE))
}

fn load_cache() -> Cache {
    let path = cache_path().ok();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.path != path {
        cache.snapshot = path
            .as_ref()
            .and_then(|p| crate::storage::read_json(p).ok())
            .unwrap_or_default();
        cache.path = path.clone();
    }
    Cache {
        path,
        snapshot: cache.snapshot.clone(),
    }
}

fn store_cache(snapshot: Snapshot) {
    let path = cache_path().ok();
    if let Some(path) = &path
        && let Err(error) = crate::storage::write_json(path, &snapshot)
    {
        crate::logging::warn(&format!(
            "Failed to persist ChatGPT browser catalog: {error:#}"
        ));
    }
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Cache { path, snapshot };
}

/// Models from the last successful picker observation. Their availability
/// decides which routes can be selected. Every browser turn still proves the
/// exact model and Power choice in the live page before sending.
/// Known `[web]` models. Empty while the opt-in is off, so pickers and routes
/// hide them even when an older catalog cache is still on disk.
pub fn cached_models() -> Vec<ChatGptWebModel> {
    if !super::chatgpt_web_instance::enabled() {
        return Vec::new();
    }
    snapshot_models(&load_cache().snapshot)
}

/// Offline discovery input for downstream refresh integration regressions.
#[cfg(any(test, feature = "test-support"))]
pub async fn refresh_models_from_discovery_for_tests(
    discovery: serde_json::Value,
) -> Result<Vec<ChatGptWebModel>> {
    record_refresh(async { parse_discovery(discovery) }).await
}

/// Fixed web IDs jcode used before model discovery (gpt-5.6-pro[web] since the
/// first web route, the others briefly on 2026-10-14), mapped to the
/// discovered model family and its Power level so saved sessions keep working.
pub fn legacy_web_alias(model: &str) -> Option<(&'static str, &'static str)> {
    Some(match model.trim() {
        "gpt-6-pro[web]" => ("gpt-6[web]", "max"),
        "gpt-6-thinking[web]" => ("gpt-6[web]", "medium"),
        "gpt-6-instant[web]" => ("gpt-6[web]", "none"),
        "gpt-5.6-pro[web]" => ("gpt-5.6-sol[web]", "max"),
        "gpt-5.6-thinking[web]" => ("gpt-5.6-sol[web]", "medium"),
        "gpt-5.6-instant[web]" => ("gpt-5.6-sol[web]", "none"),
        _ => return None,
    })
}

pub fn find_model(model: &str) -> Option<ChatGptWebModel> {
    if !jcode_provider_core::is_chatgpt_web_model(model) {
        return None;
    }
    cached_models()
        .into_iter()
        .find(|entry| entry.model == model)
}

pub fn cached_reasoning_options(model: &str) -> Vec<ChatGptWebReasoningOption> {
    let cache = load_cache();
    let available = snapshot_models(&cache.snapshot)
        .iter()
        .any(|entry| entry.model == model && entry.available);
    cache
        .snapshot
        .reasoning
        .get(model)
        .into_iter()
        .flatten()
        .filter(|option| {
            // Catalog-derived choices carry their exact upstream route.
            option.upstream.is_some()
                || reasoning_value(&option.label) == Some(option.value.as_str())
        })
        .cloned()
        .map(|mut option| {
            option.available &= available;
            option
        })
        .collect()
}

/// Refreshes the account's ChatGPT model list in jcode's private, invisible
/// browser. `sign_in` decides whether a signed-out profile may show the
/// one-time sign-in window: background prefetches never do. The spawned task
/// owns the session lock and page cleanup even if the caller is dropped.
pub async fn refresh_models_with(
    sign_in: super::chatgpt_web_instance::SignIn,
) -> Result<Vec<ChatGptWebModel>> {
    // Checked before the cache is touched, so a disabled refresh is not recorded as a failure.
    anyhow::ensure!(
        super::chatgpt_web_instance::enabled(),
        super::chatgpt_web_instance::DISABLED_MESSAGE
    );
    tokio::spawn(async move {
        let _session = lock_session().await;
        record_refresh(async move {
            let (instance, page) =
                super::chatgpt_web_instance::open_signed_in_page(sign_in).await?;
            let tab = InstanceTab {
                instance: &instance,
                page: &page,
            };
            let result = discover_on(&tab).await;
            let closed = instance.close_page(&page).await;
            match (result, closed) {
                (Ok(snapshot), Ok(())) => Ok(snapshot),
                (Err(error), _) => Err(error),
                (Ok(_), Err(error)) => {
                    Err(error.context("Failed to close the owned ChatGPT discovery tab"))
                }
            }
        })
        .await
    })
    .await
    .context("ChatGPT catalog discovery task failed")?
}

/// Background refresh. Never opens a visible window.
pub async fn refresh_models() -> Result<Vec<ChatGptWebModel>> {
    refresh_models_with(super::chatgpt_web_instance::SignIn::Never).await
}

/// Store a successful observation, or annotate the previous one with the
/// failure. A running or failed refresh never removes known availability.
async fn record_refresh(
    discovery: impl std::future::Future<Output = Result<Snapshot>>,
) -> Result<Vec<ChatGptWebModel>> {
    // Another jcode process (CLI or daemon) may have stored a newer
    // observation. Annotate the newest one instead of overwriting it.
    let newest_cached = || {
        let memory = load_cache().snapshot;
        let disk = cache_path()
            .ok()
            .and_then(|path| crate::storage::read_json::<Snapshot>(&path).ok());
        match disk {
            Some(disk) if disk.version == 1 && disk.observed_at > memory.observed_at => disk,
            _ => memory,
        }
    };
    let is_catalog = |snapshot: &Snapshot| snapshot.models.iter().any(|m| m.slug.is_some());
    match discovery.await {
        Ok(mut snapshot) => {
            if !is_catalog(&snapshot) {
                let cached = newest_cached();
                if is_catalog(&cached) {
                    // A picker fallback lacks catalog-only routes and slugs:
                    // keep the last full catalog's routes and rebuild the
                    // picker-only ones from this observation.
                    let Snapshot {
                        models,
                        mut reasoning,
                        observed_at,
                        ..
                    } = std::mem::replace(&mut snapshot, cached);
                    snapshot.models.retain(|model| model.slug.is_some());
                    snapshot
                        .reasoning
                        .retain(|id, _| snapshot.models.iter().any(|model| &model.model == id));
                    for model in models {
                        if snapshot
                            .models
                            .iter()
                            .all(|known| known.model != model.model)
                        {
                            if let Some(options) = reasoning.remove(&model.model) {
                                snapshot.reasoning.insert(model.model.clone(), options);
                            }
                            snapshot.models.push(model);
                        }
                    }
                    snapshot.observed_at = observed_at;
                    snapshot.last_refresh_error = Some(
                        "model catalog unavailable; catalog routes are from its last read".into(),
                    );
                }
            }
            let models = snapshot_models(&snapshot);
            store_cache(snapshot);
            Ok(models)
        }
        Err(error) => {
            let mut previous = newest_cached();
            if previous.version == 1 {
                previous.last_refresh_error = Some(refresh_error_summary(&error));
                store_cache(previous);
            }
            Err(error)
        }
    }
}

/// One owned ChatGPT page that discovery drives through `chatgpt_web_ui.js`.
#[async_trait::async_trait]
trait DiscoveryPage: Send + Sync {
    async fn ui(&self, request: serde_json::Value) -> Result<serde_json::Value>;
}

struct InstanceTab<'a> {
    instance: &'a super::chatgpt_web_instance::Instance,
    page: &'a super::chatgpt_web_instance::Page,
}

#[async_trait::async_trait]
impl DiscoveryPage for InstanceTab<'_> {
    async fn ui(&self, request: serde_json::Value) -> Result<serde_json::Value> {
        super::chatgpt_web_instance::ui_request(self.instance, self.page, &request).await
    }
}

/// Reads the account's model catalog, which lists every model with its
/// thinking levels and context window. Falls back to reading the picker if
/// the catalog cannot be read. Never sends a message.
async fn discover_on(page: &impl DiscoveryPage) -> Result<Snapshot> {
    use serde_json::json;
    match page
        .ui(json!({"op":"catalog"}))
        .await
        .and_then(parse_catalog)
    {
        Ok(snapshot) => return Ok(snapshot),
        Err(error) => crate::logging::warn(&format!(
            "ChatGPT model catalog unavailable, reading the picker instead: {error:#}"
        )),
    }
    discover_from_picker(page).await
}

/// Reads the picker's models, then probes each available model's Power
/// choices. Never sends a message. The UI script restores the original model
/// and Power after every probe.
async fn discover_from_picker(page: &impl DiscoveryPage) -> Result<Snapshot> {
    use serde_json::json;
    let mut discovered = page.ui(json!({"op":"discover"})).await?;
    // Validate labels and shape before using any page-derived probe input.
    parse_discovery(discovered.clone())?;
    let models = discovered
        .get_mut("models")
        .and_then(serde_json::Value::as_array_mut)
        .context("Browser discovery has no models array")?;
    for model in models {
        if model.get("available").and_then(serde_json::Value::as_bool) != Some(true) {
            continue;
        }
        let label = model
            .get("label")
            .and_then(serde_json::Value::as_str)
            .context("Browser model has no label")?;
        let probed = page.ui(json!({"op":"probe","label":label})).await?;
        model["reasoning_options"] = probed
            .get("reasoning_options")
            .cloned()
            .context("Browser reasoning probe has no choices")?;
    }
    parse_discovery(discovered)
}

#[cfg(test)]
#[path = "chatgpt_web_tests.rs"]
mod tests;
