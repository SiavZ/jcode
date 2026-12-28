// Purpose: Normalize model IDs, hydrate scoped observations and persist model capabilities and context aliases.
// Invariants: Serialize scoped writes and retain snapshot observation times. Derive long-context aliases from matching capacity data.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/model_catalog_service.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/catalog_store.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/model_catalog_refresh.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata_tests.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope_tests.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/models/hydration_tests.rs
// ├── crates/jcode-base/src/provider/models/ownership_tests.rs
// ├── crates/jcode-base/src/provider/models/quota_recovery_tests.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
// ├── crates/jcode-base/src/provider/tests/catalog_memo.rs
// ├── crates/jcode-base/src/provider/tests/catalog_subscription.rs
// ├── crates/jcode-base/src/provider/tests/model_metadata.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests/catalog_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/stream_runtime_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cancelled_replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/models_state.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_budget_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/reasoning_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/socket_state.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/transport_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_notification.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_review.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openai-runtime/src/transport_scope_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
//! Purpose: persist and hydrate native model catalog snapshots and availability.
//! Inbound: model routing, refresh completion, and account availability callers.
//! Outbound: scoped catalog services, JSON storage, and model update publication.

use super::catalog_scope::*;
use super::*;

pub(crate) fn normalize_model_id(model: &str) -> String {
    jcode_provider_core::model_id::canonical(model)
}

pub(super) fn normalize_provider_id(provider: &str) -> String {
    let provider = provider.trim();
    // The cooldown key of a `[providers.<name>]` profile. Such names are case-sensitive.
    if ["openrouter:", "anthropic-api:"]
        .iter()
        .any(|slot| provider.starts_with(slot))
    {
        return provider.to_string();
    }
    provider.to_ascii_lowercase()
}

pub(crate) fn provider_runtime_scope_key(provider: &str, account_label: Option<&str>) -> String {
    let normalized = normalize_provider_id(provider);
    match normalized.as_str() {
        "openai" => format!(
            "openai::{}",
            openai_account_scope_from_label(account_label.map(|label| label.to_string()))
        ),
        "claude" | "anthropic" => format!(
            "claude::{}",
            account_label
                .map(|label| label.trim().to_string())
                .filter(|label| !label.is_empty())
                .unwrap_or_else(current_claude_account_scope)
        ),
        _ => format!("{}::global", normalized),
    }
}

pub(super) fn current_provider_runtime_scope_key(provider: &str) -> String {
    let normalized = normalize_provider_id(provider);
    match normalized.as_str() {
        "openai" => provider_runtime_scope_key(provider, Some(&current_openai_account_scope())),
        "claude" | "anthropic" => {
            provider_runtime_scope_key(provider, Some(&current_claude_account_scope()))
        }
        _ => provider_runtime_scope_key(provider, None),
    }
}

pub(super) fn openai_static_model_ids() -> Vec<String> {
    let mut models: Vec<String> = ALL_OPENAI_MODELS.iter().map(|m| (*m).to_string()).collect();

    // Only advertise the explicit [1m] alias when the live catalog we fetched
    // says this backend exposes a >=1M context window for GPT-5.4.
    if cached_context_limit_for_model("gpt-5.4").unwrap_or_default() >= 1_000_000 {
        if let Some(index) = models.iter().position(|model| model == "gpt-5.4") {
            models.insert(index + 1, "gpt-5.4[1m]".to_string());
        } else {
            models.push("gpt-5.4[1m]".to_string());
        }
    }

    models
}

pub(super) fn anthropic_static_model_ids() -> Vec<String> {
    ALL_CLAUDE_MODELS.iter().map(|m| (*m).to_string()).collect()
}

#[cfg(test)]
pub(super) fn model_ids_with_context_aliases(models: Vec<String>) -> Vec<String> {
    let mut deduped = Vec::new();
    let mut seen = HashSet::new();

    for model in models {
        let normalized = normalize_model_id(&model);
        if normalized.is_empty() {
            continue;
        }
        if seen.insert(model.clone()) {
            deduped.push(model);
        }
        if model_exposes_1m_alias(&normalized) {
            let alias = format!("{}[1m]", normalized);
            if seen.insert(alias.clone()) {
                deduped.push(alias);
            }
        }
    }

    deduped
}

/// Whether a `<model>[1m]` long-context picker alias should be surfaced.
///
/// For *known* Claude models this is authoritative: only opt-in 1M models (Opus
/// 4.6, Sonnet 4.6) get an alias. Native-1M models (Opus 4.8, 4.7) already use
/// 1M by default, so a `[1m]` alias would be a redundant duplicate, and
/// 200K-only models (Sonnet 4.5, which the live catalog wrongly advertises as
/// 1M) get no alias. Unknown/future Claude ids and all non-Claude models keep
/// the prior behavior: alias when the cached catalog limit is >= 1M.
#[cfg(test)]
pub(super) fn model_exposes_1m_alias(normalized_model: &str) -> bool {
    if normalized_model.starts_with("claude-") {
        let mode = jcode_provider_core::anthropic_context_mode(normalized_model);
        // Only trust the classifier for models it actually recognizes; for
        // anything it maps to `Standard` we can't tell a genuine 200K model from
        // an unrecognized future one, so fall back to the catalog heuristic.
        if mode != jcode_provider_core::AnthropicContextMode::Standard {
            return mode.exposes_1m_alias();
        }
    }
    cached_context_limit_for_model(normalized_model).unwrap_or_default() >= 1_000_000
}

pub(super) fn model_ids_with_context_aliases_for_scope(
    models: Vec<String>,
    provider: &str,
    scope: &str,
) -> Vec<String> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for model in models {
        let normalized = normalize_model_id(&model);
        if normalized.is_empty() {
            continue;
        }
        if seen.insert(model.clone()) {
            result.push(model);
        }
        let mode = jcode_provider_core::anthropic_context_mode(&normalized);
        let exposes_alias = if normalized.starts_with("claude-")
            && mode != jcode_provider_core::AnthropicContextMode::Standard
        {
            mode.exposes_1m_alias()
        } else {
            cached_context_limit_for_scope(provider, scope, &normalized).unwrap_or_default()
                >= 1_000_000
        };
        if exposes_alias {
            let alias = format!("{normalized}[1m]");
            if seen.insert(alias.clone()) {
                result.push(alias);
            }
        }
    }
    result
}

pub(super) fn live_catalog_model_ids(
    service: &ModelCatalogService,
    scope: &str,
) -> Option<Vec<String>> {
    let provider = if std::ptr::eq(service, &*ANTHROPIC_MODEL_CATALOG_SERVICE) {
        "claude"
    } else {
        "openai"
    };
    service
        .model_ids(scope)
        .map(|models| model_ids_with_context_aliases_for_scope(models, provider, scope))
}

pub(super) fn load_openai_catalog_from_disk(scope: &str) -> Option<Vec<String>> {
    hydrate_catalog_cache_from_disk(
        OPENAI_MODEL_CATALOG_CACHE_FILE,
        scope,
        &OPENAI_MODEL_CATALOG_SERVICE,
    )
}

pub(super) fn load_anthropic_catalog_from_disk(scope: &str) -> Option<Vec<String>> {
    hydrate_catalog_cache_from_disk(
        ANTHROPIC_MODEL_CATALOG_CACHE_FILE,
        scope,
        &ANTHROPIC_MODEL_CATALOG_SERVICE,
    )
}

pub(super) fn observed_at_unix_secs(observed_at: SystemTime) -> u64 {
    observed_at
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub(super) fn system_time_from_unix_secs(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

pub(super) fn save_persisted_model_catalog_store(
    file_name: &str,
    store: &(impl Serialize + ?Sized),
) {
    let Ok(path) = model_catalog_cache_path(file_name) else {
        return;
    };
    if let Err(err) = crate::storage::write_json(&path, store) {
        crate::logging::warn(&format!(
            "Failed to persist model catalog cache {}: {}",
            path.display(),
            err
        ));
    }
}

pub(super) fn persist_scoped_model_catalog(
    file_name: &str,
    scope: &str,
    models: &[String],
    context_limits: &HashMap<String, usize>,
    reasoning_efforts: &HashMap<String, Vec<String>>,
    service_tiers: &HashMap<String, Vec<String>>,
    observed_at: SystemTime,
) {
    if models.is_empty() {
        return;
    }

    // Independently refreshed routes share one file. Serialize read-modify-write
    // so simultaneous API/OAuth completions cannot discard the other's scope.
    static STORE_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = STORE_WRITE_LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut store = load_persisted_model_catalog_store(file_name).unwrap_or_default();
    let view = borrowed_catalog_store(
        &mut store,
        scope,
        BorrowedScope {
            models,
            context_limits,
            reasoning_efforts,
            service_tiers,
            observed_at_unix_secs: observed_at_unix_secs(observed_at),
        },
    );
    save_persisted_model_catalog_store(file_name, &view);
}

pub(super) fn hydrate_catalog_cache_from_disk(
    file_name: &str,
    scope: &str,
    service: &ModelCatalogService,
) -> Option<Vec<String>> {
    let mut store = load_persisted_model_catalog_store(file_name)?;
    let persisted = store.scopes.remove(scope)?;
    if persisted.models.is_empty() {
        return None;
    }

    let mut normalized = HashSet::new();
    for model in &persisted.models {
        let normalized_model = normalize_model_id(model);
        if !normalized_model.is_empty() {
            normalized.insert(normalized_model);
        }
    }
    if normalized.is_empty() {
        return None;
    }

    let observed_at = system_time_from_unix_secs(persisted.observed_at_unix_secs);
    service.hydrate_scope_models_from_snapshot(scope, normalized, observed_at);
    if !persisted.context_limits.is_empty() {
        let provider = if file_name == ANTHROPIC_MODEL_CATALOG_CACHE_FILE {
            "claude"
        } else {
            "openai"
        };
        populate_context_limits_for_scope(provider, scope, persisted.context_limits);
    }

    let provider = if file_name == ANTHROPIC_MODEL_CATALOG_CACHE_FILE {
        "claude"
    } else {
        "openai"
    };
    Some(model_ids_with_context_aliases_for_scope(
        persisted.models,
        provider,
        scope,
    ))
}

pub fn cached_anthropic_model_ids() -> Option<Vec<String>> {
    let scope = current_anthropic_catalog_scope();
    cached_anthropic_model_ids_for_scope(&scope)
}

pub fn cached_anthropic_model_ids_for_scope(scope: &str) -> Option<Vec<String>> {
    live_catalog_model_ids(&ANTHROPIC_MODEL_CATALOG_SERVICE, scope)
        .or_else(|| load_anthropic_catalog_from_disk(scope))
}

pub fn cached_openai_model_ids() -> Option<Vec<String>> {
    cached_openai_model_ids_for_scope(&current_openai_account_scope())
}

pub fn cached_openai_model_ids_for_scope(scope: &str) -> Option<Vec<String>> {
    // Compatible profile snapshots have no credential provenance. They cannot
    // seed native availability after key rotation, even at the same endpoint.
    live_catalog_model_ids(&OPENAI_MODEL_CATALOG_SERVICE, scope)
        .or_else(|| load_openai_catalog_from_disk(scope))
}

/// Return model-specific OpenAI reasoning capabilities for the active account
/// from its scoped disk snapshot. Live refreshes update provider-local state
/// directly; this keeps startup exact before the first refresh completes.
pub fn cached_openai_reasoning_efforts() -> Option<HashMap<String, Vec<String>>> {
    cached_openai_reasoning_efforts_for_scope(&current_openai_account_scope())
}

pub fn cached_openai_reasoning_efforts_for_scope(
    scope: &str,
) -> Option<HashMap<String, Vec<String>>> {
    let mut store = load_persisted_model_catalog_store(OPENAI_MODEL_CATALOG_CACHE_FILE)?;
    let efforts = store.scopes.remove(scope)?.reasoning_efforts;
    (!efforts.is_empty()).then_some(efforts)
}

/// Return the account-scoped service tier snapshot. Missing model entries are
/// unknown, but present empty vectors are authoritative capability denials.
pub fn cached_openai_service_tiers_for_scope(scope: &str) -> Option<HashMap<String, Vec<String>>> {
    let mut store = load_persisted_model_catalog_store(OPENAI_MODEL_CATALOG_CACHE_FILE)?;
    Some(store.scopes.remove(scope)?.service_tiers)
}

/// Snapshot credential-scoped capacity once for a failover search. The legacy
/// process-wide context cache contains Codex limits and must not constrain a
/// platform API route (or a different saved Codex account).
pub(crate) fn openai_route_context_limit_resolver() -> impl Fn(&str, &str) -> Option<usize> {
    let store = load_persisted_model_catalog_store(OPENAI_MODEL_CATALOG_CACHE_FILE);
    let api_scope = configured_openai_api_key_catalog_scope();
    let oauth_scope = current_openai_account_scope();
    move |model, api_method| {
        let scope = if matches!(
            jcode_provider_core::ModelRouteApiMethod::parse(api_method),
            jcode_provider_core::ModelRouteApiMethod::OpenAIApiKey
        ) {
            api_scope.as_deref()
        } else {
            Some(jcode_provider_core::oauth_account_label(api_method).unwrap_or(&oauth_scope))
        };
        context_limit_for_model_with_provider_and_cache(model, Some("openai"), |model| {
            scope
                .and_then(|scope| store.as_ref()?.scopes.get(scope))
                .and_then(|catalog| catalog.context_limits.get(model))
                .copied()
        })
    }
}

/// Look up a cached context limit for a model.
pub fn cached_context_limit_for_model(model: &str) -> Option<usize> {
    let cached = CONTEXT_LIMIT_CACHE.read().ok()?.get(model).copied();
    cached.or_else(|| catalog_metadata::current_native_context_limit(model, None))
}
