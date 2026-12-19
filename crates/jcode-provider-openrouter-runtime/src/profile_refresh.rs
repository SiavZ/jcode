// Purpose: Refresh compatible and standard OpenRouter catalogs outside the active runtime slot.
// Invariants: Use the dedicated namespace and publish only material changes while releasing refresh reservations.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/profile_refresh.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_fetch.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_retry.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/profile_refresh.rs
// └── crates/jcode-provider-openrouter-runtime/src/lib.rs
use super::*;

use super::background_refresh::models_fingerprint;
use super::catalog_retry::{
    begin_profile_catalog_refresh, finish_profile_catalog_refresh,
    finish_profile_catalog_refresh_with_outcome,
};

pub fn maybe_schedule_openai_compatible_profile_catalog_refresh(
    profile: jcode_base::provider_catalog::OpenAiCompatibleProfile,
    context: &'static str,
) -> bool {
    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(profile);
    if !begin_profile_catalog_refresh(&resolved.id) {
        return false;
    }

    let Some(api_base) = normalize_api_base(&resolved.api_base) else {
        finish_profile_catalog_refresh(&resolved.id);
        return false;
    };
    let auth = if let Some(key) = load_openai_compatible_profile_api_key(&resolved) {
        ProviderAuth::AuthorizationBearer {
            token: key,
            label: resolved.api_key_env.clone(),
        }
    } else if !resolved.requires_api_key {
        ProviderAuth::None {
            label: "local endpoint (no auth)".to_string(),
        }
    } else {
        finish_profile_catalog_refresh(&resolved.id);
        return false;
    };

    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        finish_profile_catalog_refresh(&resolved.id);
        return false;
    };

    let profile_id = resolved.id.clone();
    let display_name = resolved.display_name.clone();
    let previous_fingerprint =
        jcode_provider_openrouter::load_disk_cache_entry_for_namespace(&profile_id)
            .map_or_else(String::new, |cache| models_fingerprint(&cache.models));
    handle.spawn(async move {
        let models_cache = Arc::new(RwLock::new(ModelsCache::default()));
        let result = fetch_models_from_api(
            jcode_provider_core::shared_http_client(),
            api_base,
            auth,
            models_cache,
            Some(profile_id.clone()),
        )
        .await;
        let succeeded = result.is_ok();
        match result {
            Ok(models) => {
                let updated = models_fingerprint(&models) != previous_fingerprint;
                if updated {
                    jcode_base::logging::info(&format!(
                        "Refreshed OpenAI-compatible profile model catalog in background ({}): {} via {} models",
                        context,
                        display_name,
                        models.len()
                    ));
                    jcode_base::bus::Bus::global().publish_models_updated();
                } else {
                    jcode_base::logging::info(&format!(
                        "OpenAI-compatible profile model catalog refresh produced no material change ({}): {} via {} models",
                        context,
                        display_name,
                        models.len()
                    ));
                }
            }
            Err(error) => jcode_base::logging::info(&format!(
                "Failed to refresh OpenAI-compatible profile model catalog in background ({}): {} ({})",
                context, display_name, error
            )),
        }
        finish_profile_catalog_refresh_with_outcome(&profile_id, succeeded);
    });

    true
}

/// Schedule a background refresh of the *standard* OpenRouter model catalog
/// (the `openrouter` cache namespace), even when standard OpenRouter is not the
/// active provider occupying the shared OpenRouter/OpenAI-compatible runtime
/// slot.
///
/// This matters when a direct OpenAI-compatible profile (e.g. NVIDIA NIM, Groq)
/// is the startup default: that profile owns the single shared slot, so the
/// standard OpenRouter catalog would otherwise never be fetched and its models
/// (e.g. `openrouter/owl-alpha`) would never appear in `/model`. The model
/// picker reads the standard catalog from the `openrouter` disk-cache namespace
/// via `configured_standard_openrouter_profile_routes`; this populates it.
pub fn maybe_schedule_standard_openrouter_catalog_refresh(context: &'static str) -> bool {
    // This always targets canonical openrouter.ai with OPENROUTER_API_KEY and
    // writes to the dedicated `openrouter` cache namespace. It must run even
    // when JCODE_OPENROUTER_* env vars are set by an active named profile
    // (e.g. NVIDIA NIM via `[providers.mynvidia]`, which sets
    // JCODE_OPENROUTER_API_BASE to the NVIDIA endpoint): that profile owns the
    // shared slot and points the live runtime elsewhere, but standard
    // OpenRouter's catalog still needs its own refresh so `/model` can list it
    // (issue #292). Hence we deliberately ignore the shared-slot runtime env.
    let Some(api_key) = load_api_key_from_env_or_config(DEFAULT_API_KEY_NAME, DEFAULT_ENV_FILE)
    else {
        return false;
    };

    let namespace = "openrouter";

    // Only refresh when the cached standard catalog is missing or stale. A
    // present-but-stale cache is the common upgrade case: a user who first ran
    // an older build (before a model like `openrouter/owl-alpha` existed) has a
    // non-empty `openrouter` namespace cache that would otherwise never update
    // while a direct profile owns the shared slot. Reuse the shared 24h catalog
    // TTL so we self-heal on the next picker render after an upgrade.
    let cache_is_fresh = current_unix_secs()
        .zip(jcode_provider_openrouter::load_disk_cache_entry_for_namespace(namespace))
        .map(|(now, cache)| {
            !cache.models.is_empty()
                && now.saturating_sub(cache.cached_at) < STANDARD_OPENROUTER_CATALOG_TTL_SECS
        })
        .unwrap_or(false);
    if cache_is_fresh {
        return false;
    }

    if !begin_profile_catalog_refresh(namespace) {
        return false;
    }

    let Some(api_base) = normalize_api_base(DEFAULT_API_BASE) else {
        finish_profile_catalog_refresh(namespace);
        return false;
    };

    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        finish_profile_catalog_refresh(namespace);
        return false;
    };

    let auth = ProviderAuth::AuthorizationBearer {
        token: api_key,
        label: DEFAULT_API_KEY_NAME.to_string(),
    };
    let previous_fingerprint =
        jcode_provider_openrouter::load_disk_cache_entry_for_namespace(namespace)
            .map_or_else(String::new, |cache| models_fingerprint(&cache.models));
    handle.spawn(async move {
        let models_cache = Arc::new(RwLock::new(ModelsCache::default()));
        let result = fetch_models_from_api(
            jcode_provider_core::shared_http_client(),
            api_base,
            auth,
            models_cache,
            Some(namespace.to_string()),
        )
        .await;
        let succeeded = result.is_ok();
        match result {
            Ok(models) => {
                let updated = models_fingerprint(&models) != previous_fingerprint;
                if updated {
                    jcode_base::logging::info(&format!(
                        "Refreshed standard OpenRouter model catalog in background ({}): {} models",
                        context,
                        models.len()
                    ));
                    jcode_base::bus::Bus::global().publish_models_updated();
                } else {
                    jcode_base::logging::info(&format!(
                        "Standard OpenRouter model catalog refresh produced no material change ({}): {} models",
                        context,
                        models.len()
                    ));
                }
            }
            Err(error) => jcode_base::logging::info(&format!(
                "Failed to refresh standard OpenRouter model catalog in background ({}): {}",
                context, error
            )),
        }
        finish_profile_catalog_refresh_with_outcome(namespace, succeeded);
    });

    true
}
