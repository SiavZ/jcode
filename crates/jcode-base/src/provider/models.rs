// Purpose: Own native catalog services, persisted snapshot overlays, subscription gates and provider lookup exports.
// Invariants: Separate endpoint and credential scopes and preserve other scopes when serializing a replacement snapshot.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider/cursor.rs
// ├── crates/jcode-base/src/provider/model_catalog_refresh.rs
// ├── crates/jcode-base/src/provider/model_catalog_service.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/catalog_store.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models/ownership_tests.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// ├── crates/jcode-base/src/provider/models_helpers_01.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [test]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_manifest.rs
// ├── crates/jcode-base/src/auth/provider_keys_1_tests.rs
// ├── crates/jcode-base/src/config_tests/reload.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_catalog_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_tests.rs
// ├── crates/jcode-base/src/provider/exports.rs
// ├── crates/jcode-base/src/provider/jcode.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_catalog_refresh.rs
// ├── crates/jcode-base/src/provider/model_picker_routes.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope_tests.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/models/hydration_tests.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models/ownership_tests.rs
// ├── crates/jcode-base/src/provider/models/quota_recovery_tests.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
// ├── crates/jcode-base/src/provider/tests/catalog_memo.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/model_metadata.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution_additional_tests.rs
// ├── crates/jcode-base/src/provider/tests/profile_catalog.rs
// ├── crates/jcode-base/src/provider/tests/subscription_policy.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/model_selection.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/stream_runtime_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/transport_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── crates/jcode-provider-openrouter-runtime/src/wire_cases_1_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// └── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
//! Purpose: native model catalogs, capability caches, and route availability.
//! Inbound: provider runtimes, picker listings, and structured model routes.
//! Outbound: endpoint-scoped services, catalog HTTP fetchers, and disk snapshots.

use crate::auth;
use crate::provider::cursor;

#[path = "models_catalog.rs"]
mod catalog;
#[cfg(any(test, feature = "test-support"))]
pub use catalog::{OpenAICatalogTestEndpoint, openai_catalog_test_endpoint};
#[path = "model_catalog_refresh.rs"]
mod catalog_refresh;
#[path = "model_catalog_service.rs"]
mod catalog_service;
use catalog_refresh::note_openai_model_catalog_refresh_attempt_for_scope;
pub use catalog_refresh::{
    begin_anthropic_model_catalog_refresh, begin_anthropic_model_catalog_refresh_for_scope,
    begin_forced_anthropic_model_catalog_refresh_for_scope, begin_openai_model_catalog_refresh,
    begin_openai_model_catalog_refresh_for_scope, finish_anthropic_model_catalog_refresh_for_scope,
    finish_openai_model_catalog_refresh, finish_openai_model_catalog_refresh_for_scope,
    note_openai_model_catalog_refresh_attempt, should_refresh_anthropic_model_catalog,
    should_refresh_anthropic_model_catalog_for_scope, should_refresh_openai_model_catalog,
    should_refresh_openai_model_catalog_for_scope,
};

use anyhow::Result;
#[cfg(test)]
pub(crate) use catalog::parse_anthropic_model_catalog;
pub use catalog::{
    AnthropicModelCatalog, ModelCatalogHttpStatus, OpenAIModelCatalog,
    fetch_anthropic_model_catalog, fetch_anthropic_model_catalog_oauth,
    fetch_openai_api_key_model_catalog, fetch_openai_api_key_model_catalog_at_endpoint,
    fetch_openai_context_limits, fetch_openai_model_catalog,
};
use catalog_service::{ModelCatalogService, RuntimeModelUnavailability};
use jcode_provider_core::{
    ALL_CLAUDE_MODELS, ALL_OPENAI_MODELS, ModelCapabilities, OPENAI_API_ONLY_PRO_MODELS,
    context_limit_for_model_with_provider_and_cache, core_provider_for_model_with_hint,
    is_openai_api_only_pro_model, provider_key_from_hint, shared_http_client,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::RwLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const OPENAI_MODEL_CATALOG_CACHE_FILE: &str = "openai_model_catalog_cache.json";
const ANTHROPIC_MODEL_CATALOG_CACHE_FILE: &str = "anthropic_model_catalog_cache.json";

#[path = "models/catalog_store.rs"]
mod catalog_store;
use catalog_store::{
    PersistedModelCatalogScope, PersistedModelCatalogStore, load_persisted_model_catalog_store,
    model_catalog_cache_path,
};

// Keep field order identical to PersistedModelCatalogScope. Only the refreshed
// payload is borrowed, avoiding deep copies made solely for serialization.
#[derive(Serialize)]
struct BorrowedScope<'a> {
    models: &'a [String],
    context_limits: &'a HashMap<String, usize>,
    reasoning_efforts: &'a HashMap<String, Vec<String>>,
    service_tiers: &'a HashMap<String, Vec<String>>,
    observed_at_unix_secs: u64,
}

struct ScopeOverlay<'a> {
    scopes: &'a HashMap<String, PersistedModelCatalogScope>,
    scope: &'a str,
    replacement: BorrowedScope<'a>,
}

impl Serialize for ScopeOverlay<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.scopes.len()))?;
        for (scope, snapshot) in self.scopes {
            if scope == self.scope {
                map.serialize_entry(scope, &self.replacement)?;
            } else {
                map.serialize_entry(scope, snapshot)?;
            }
        }
        map.end()
    }
}

#[derive(Serialize)]
struct StoreOverlay<'a> {
    scopes: ScopeOverlay<'a>,
}

fn borrowed_catalog_store<'a>(
    store: &'a mut PersistedModelCatalogStore,
    scope: &'a str,
    replacement: BorrowedScope<'a>,
) -> StoreOverlay<'a> {
    // Insert exactly as the owned path did, preserving HashMap bucket order
    // even for a new scope. The discarded old payload is no longer needed.
    // Empty placeholders allocate no model/context/capability collections.
    store.scopes.insert(
        scope.to_string(),
        PersistedModelCatalogScope {
            models: Vec::new(),
            context_limits: HashMap::new(),
            reasoning_efforts: HashMap::new(),
            service_tiers: HashMap::new(),
            observed_at_unix_secs: replacement.observed_at_unix_secs,
        },
    );
    StoreOverlay {
        scopes: ScopeOverlay {
            scopes: &store.scopes,
            scope,
            replacement,
        },
    }
}

#[cfg(test)]
pub(crate) fn filtered_display_models(models: impl IntoIterator<Item = String>) -> Vec<String> {
    models
        .into_iter()
        .filter(|model| {
            !crate::subscription_catalog::is_runtime_mode_enabled()
                || crate::subscription_catalog::is_model_allowed_for_current_tier(model)
        })
        .collect()
}

pub(crate) fn ensure_model_allowed_for_subscription(model: &str) -> Result<()> {
    if !crate::subscription_catalog::is_runtime_mode_enabled() {
        return Ok(());
    }
    match crate::subscription_catalog::find_curated_model(model) {
        None => {
            anyhow::bail!(
                "Model '{}' is not included in the current jcode subscription catalog",
                model
            );
        }
        Some(curated) => {
            let tier = crate::subscription_catalog::effective_tier();
            if !tier.allows(curated.min_tier) {
                anyhow::bail!(
                    "Model '{}' requires the {} tier (current tier: {}). Upgrade your jcode subscription to use it.",
                    curated.display_name,
                    curated.min_tier.display_name(),
                    tier.display_name()
                );
            }
        }
    }
    Ok(())
}

/// Dynamic cache of model context window sizes, populated from API at startup.
static CONTEXT_LIMIT_CACHE: std::sync::LazyLock<RwLock<HashMap<String, usize>>> =
    std::sync::LazyLock::new(|| RwLock::new(HashMap::new()));

/// Isolate context-limit state for a hermetic test and restore it on drop.
///
/// Restoration also runs during panic unwinding.
/// Callers must hold `storage::lock_test_env()` while this guard is alive.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub struct ContextLimitCacheGuardForTests {
    saved: HashMap<String, usize>,
}

#[cfg(any(test, feature = "test-support"))]
impl ContextLimitCacheGuardForTests {
    pub fn new() -> Self {
        let mut cache = CONTEXT_LIMIT_CACHE
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self {
            saved: std::mem::take(&mut *cache),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Default for ContextLimitCacheGuardForTests {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for ContextLimitCacheGuardForTests {
    fn drop(&mut self) {
        let mut cache = CONTEXT_LIMIT_CACHE
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = std::mem::take(&mut self.saved);
    }
}

#[derive(Debug, Clone)]
struct RuntimeProviderUnavailability {
    generation: u64,
    reason: String,
    recorded_at: Instant,
    observed_at: SystemTime,
}

/// Dynamic cache of models actually available for this account (populated from provider APIs).
/// When populated, only models in this set should be offered/accepted for that account/provider.
static OPENAI_MODEL_CATALOG_SERVICE: std::sync::LazyLock<ModelCatalogService> =
    std::sync::LazyLock::new(|| {
        ModelCatalogService::new(
            ACCOUNT_MODEL_CACHE_TTL,
            ACCOUNT_MODEL_REFRESH_RETRY_INTERVAL,
            RUNTIME_UNAVAILABLE_TTL,
        )
    });
static ANTHROPIC_MODEL_CATALOG_SERVICE: std::sync::LazyLock<ModelCatalogService> =
    std::sync::LazyLock::new(|| {
        ModelCatalogService::new(
            ACCOUNT_MODEL_CACHE_TTL,
            ACCOUNT_MODEL_REFRESH_RETRY_INTERVAL,
            RUNTIME_UNAVAILABLE_TTL,
        )
    });
static ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS: std::sync::LazyLock<
    RwLock<HashMap<String, RuntimeProviderUnavailability>>,
> = std::sync::LazyLock::new(|| RwLock::new(HashMap::new()));
const ACCOUNT_MODEL_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const RUNTIME_UNAVAILABLE_TTL: Duration = Duration::from_secs(10 * 60);
const PROVIDER_RUNTIME_UNAVAILABLE_TTL: Duration = Duration::from_secs(5 * 60);
const ACCOUNT_MODEL_REFRESH_RETRY_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountModelAvailabilityState {
    Available,
    Unavailable,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct AccountModelAvailability {
    pub state: AccountModelAvailabilityState,
    pub reason: Option<String>,
    pub source: &'static str,
    pub observed_at: Option<SystemTime>,
}

#[path = "models/catalog_metadata.rs"]
mod catalog_metadata;
pub use catalog_metadata::{
    cached_context_limit_for_scope, context_limit_for_model_in_scope,
    format_account_model_availability_detail, populate_context_limits_for_scope,
};
#[path = "models/catalog_scope.rs"]
mod catalog_scope;
pub use catalog_scope::{
    anthropic_catalog_scope_for_endpoint, anthropic_catalog_scope_for_route,
    openai_catalog_scope_for_credential, openai_catalog_scope_for_endpoint,
};
use catalog_scope::{
    configured_openai_api_key_catalog_scope, current_anthropic_catalog_scope,
    current_openai_account_scope,
};
#[path = "models/model_catalog_state.rs"]
mod model_catalog_state;
pub(crate) use model_catalog_state::openai_route_context_limit_resolver;
use model_catalog_state::{
    anthropic_static_model_ids, current_provider_runtime_scope_key, openai_static_model_ids,
};
pub use model_catalog_state::{
    cached_anthropic_model_ids, cached_anthropic_model_ids_for_scope,
    cached_context_limit_for_model, cached_openai_model_ids, cached_openai_model_ids_for_scope,
    cached_openai_reasoning_efforts, cached_openai_reasoning_efforts_for_scope,
    cached_openai_service_tiers_for_scope,
};
mod catalog_updates;
#[cfg(test)]
pub(crate) use catalog_updates::refresh_saved_anthropic_model_catalogs_with;
pub use catalog_updates::{
    clear_model_unavailable_for_account, clear_model_unavailable_for_scope,
    persist_anthropic_model_catalog, persist_anthropic_model_catalog_for_scope,
    persist_openai_model_catalog, persist_openai_model_catalog_for_scope, populate_account_models,
    populate_account_models_for_scope, populate_anthropic_models,
    populate_anthropic_models_for_scope, populate_context_limits,
    populate_context_limits_from_config, populate_context_limits_from_config_value,
    record_model_unavailable_for_account, record_model_unavailable_for_scope,
    refresh_openai_model_catalog_in_background,
    refresh_openai_model_catalog_in_background_at_endpoint,
    refresh_openai_model_catalog_in_background_for_scope, refresh_saved_anthropic_model_catalogs,
    should_refresh_saved_anthropic_model_catalogs,
};
#[cfg(test)]
use model_catalog_state::{
    hydrate_catalog_cache_from_disk, model_ids_with_context_aliases, observed_at_unix_secs,
    persist_scoped_model_catalog, save_persisted_model_catalog_store, system_time_from_unix_secs,
};
pub(crate) use model_catalog_state::{normalize_model_id, provider_runtime_scope_key};
/// Test-only: clear the process-global in-memory model catalogs. The catalog
/// services are statics shared by every test in the process; a test that
/// hydrates a scope (directly or via `persist_*` + `cached_*`) otherwise leaks
/// fixture models into later tests' `known_*_model_ids()` validation.
#[cfg(any(test, feature = "test-support"))]
pub fn reset_model_catalog_services_for_tests() {
    catalog_metadata::reset_scoped_metadata_for_tests();
    OPENAI_MODEL_CATALOG_SERVICE.reset_for_tests();
    ANTHROPIC_MODEL_CATALOG_SERVICE.reset_for_tests();
}

#[cfg(test)]
pub(crate) fn merge_openai_model_ids(dynamic_models: Vec<String>) -> Vec<String> {
    let mut models = openai_static_model_ids();
    let mut seen: HashSet<String> = models
        .iter()
        .map(|model| normalize_model_id(model))
        .collect();
    let mut extras = Vec::new();

    for model in dynamic_models {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            continue;
        }

        let normalized = normalize_model_id(trimmed);
        if normalized.is_empty() || !seen.insert(normalized) {
            continue;
        }

        extras.push(trimmed.to_string());
    }

    extras.sort();
    models.extend(extras);
    models
}

#[cfg(test)]
pub(crate) fn merge_anthropic_model_ids(dynamic_models: Vec<String>) -> Vec<String> {
    let mut models = anthropic_static_model_ids();
    let mut seen: HashSet<String> = models
        .iter()
        .map(|model| normalize_model_id(model))
        .collect();
    let mut extras = Vec::new();

    for model in dynamic_models {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            continue;
        }

        let normalized = normalize_model_id(trimmed);
        if normalized.is_empty() || !seen.insert(normalized) {
            continue;
        }

        extras.push(trimmed.to_string());
    }

    extras.sort();
    models.extend(extras);
    models
}

#[path = "model_provider_availability.rs"]
mod provider_availability;
pub use provider_availability::*;

mod availability;
pub use availability::*;

/// Detect which provider a model belongs to
pub fn provider_for_model(model: &str) -> Option<&'static str> {
    provider_for_model_with_hint(model, None)
}

include!("models_helpers_01.rs");

#[cfg(test)]
#[path = "models/ownership_tests.rs"]
mod catalog_ownership_tests;

#[cfg(test)]
mod scoped_refresh_tests {
    use super::*;

    #[test]
    fn saved_account_background_refresh_uses_captured_scope() {
        let scope = format!(
            "captured-refresh-test-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        );
        assert!(!OPENAI_MODEL_CATALOG_SERVICE.refresh_throttled(&scope));
        assert!(begin_openai_model_catalog_refresh_for_scope(&scope));
        refresh_openai_model_catalog_in_background_for_scope(
            String::new(),
            true,
            "scope-test",
            scope.clone(),
        );
        assert!(
            OPENAI_MODEL_CATALOG_SERVICE.refresh_throttled(&scope),
            "completion must apply retry throttling to the captured scope, not the active login"
        );
    }
}
