// Purpose: Merge direct profiles and OpenRouter endpoints, including provider alternatives and cached pricing.
// Invariants: Skip the active direct profile during config expansion and restrict alternate routes to cataloged models.
// Outbound module/file tree:
// crates/jcode-base/src/provider/catalog_routes/openrouter.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/direct_profile_routes.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/openrouter.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/catalog_routes/openrouter.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// └── crates/jcode-base/src/provider/catalog_routes/profile_tests.rs
use super::*;

/// Configured OpenAI-compatible profiles (NVIDIA NIM, Groq, ...), excluding
/// the active direct profile which contributes through the OpenRouter path.
/// Returns whether any routes were added.
pub(super) fn append_openai_compatible_profile_routes(
    provider: &MultiProvider,
    routes: &mut Vec<ModelRoute>,
) -> bool {
    let active_direct_openai_compatible_api_method = provider
        .openrouter_provider()
        .and_then(|openrouter| openrouter.direct_openai_compatible_route_parts())
        .map(|(_, api_method, _)| api_method);
    let mut added_any = false;
    for profile in crate::provider_catalog::openai_compatible_profiles()
        .iter()
        .copied()
    {
        if !crate::provider_catalog::openai_compatible_profile_is_configured(profile) {
            continue;
        }
        let resolved = crate::provider_catalog::resolve_openai_compatible_profile(profile);
        let api_method = format!("openai-compatible:{}", resolved.id);

        // The active OpenRouter/OpenAI-compatible provider contributes its own
        // live memory/disk catalog below. Do not preempt it with the generic
        // configured-profile path, because its in-memory catalog may be newer
        // than the disk snapshot that this non-active profile path can read.
        if active_direct_openai_compatible_api_method.as_deref() == Some(api_method.as_str()) {
            continue;
        }

        let profile_routes = direct_openai_compatible_profile_routes(profile);
        added_any |= !profile_routes.is_empty();
        routes.extend(profile_routes);
    }

    // User-defined named provider profiles (`[providers.<name>]` in
    // config.toml). Their statically declared `[[providers.<name>.models]]`
    // entries (and `default_model`) must surface in the picker with a route
    // back to that profile, even when the profile is not the active provider
    // (issue #444).
    for (profile_name, profile_config) in &crate::config::config().providers {
        let api_method = format!("openai-compatible:{}", profile_name);
        // The active runtime already contributes this profile's models (with
        // live-catalog freshness) via the OpenRouter slot path.
        if active_direct_openai_compatible_api_method.as_deref() == Some(api_method.as_str()) {
            continue;
        }
        let named_routes = named_provider_profile_routes(profile_name, profile_config);
        let named_routes = without_existing_model_routes(routes, named_routes);
        added_any |= !named_routes.is_empty();
        routes.extend(named_routes);
    }
    added_any
}

/// OpenRouter models with per-provider endpoint routes, plus the direct
/// OpenAI-compatible runtime path that shares the OpenRouter transport.
pub(super) fn append_openrouter_routes(
    provider: &MultiProvider,
    routes: &mut Vec<ModelRoute>,
    stats: &mut OpenRouterRouteStats,
) {
    let Some(openrouter) = provider.openrouter_provider() else {
        return;
    };
    let has_openrouter = true;
    let current_openrouter_model = openrouter.model();
    let supports_openrouter_provider_features = openrouter.supports_provider_routing_features();
    let mut scheduled_endpoint_refreshes = 0usize;
    for model in openrouter.available_models_display() {
        stats.models += 1;
        let cached = if supports_openrouter_provider_features {
            openrouter::load_endpoints_disk_cache_public(&model)
        } else {
            None
        };
        let cache_age = cached.as_ref().map(|(_, age)| *age);
        if supports_openrouter_provider_features
            && (model == current_openrouter_model || scheduled_endpoint_refreshes < 8)
            && openrouter.maybe_schedule_endpoint_refresh_for_display(
                &model,
                cache_age,
                "model picker route hydration",
            )
        {
            scheduled_endpoint_refreshes += 1;
            stats.scheduled_endpoint_refreshes += 1;
        }
        let age_str = cached.as_ref().map(|(_, age)| {
            if *age < 3600 {
                format!("{}m ago", age / 60)
            } else if *age < 86400 {
                format!("{}h ago", age / 3600)
            } else {
                format!("{}d ago", age / 86400)
            }
        });
        // Auto route: hint which provider it would likely pick
        let auto_detail = cached
            .as_ref()
            .and_then(|(eps, _)| {
                eps.first().map(|ep| {
                    let endpoint_detail = ep.detail_string();
                    if endpoint_detail.trim().is_empty() {
                        format!("→ {}", ep.provider_name)
                    } else {
                        format!("→ {} · {}", ep.provider_name, endpoint_detail)
                    }
                })
            })
            .unwrap_or_default();
        if supports_openrouter_provider_features {
            routes.push(build_openrouter_auto_route(
                &model,
                has_openrouter,
                auto_detail,
            ));
        } else {
            let (provider, api_method, detail) = openrouter
                .direct_openai_compatible_route_parts()
                .unwrap_or_else(|| {
                    (
                        "OpenAI-compatible".to_string(),
                        "openai-compatible".to_string(),
                        "custom endpoint".to_string(),
                    )
                });
            routes.push(ModelRoute {
                catalog_metadata: openrouter.model_metadata(&model),
                model: model.clone(),
                provider,
                api_method,
                available: has_openrouter,
                detail,
                usage: None,
                cheapness: None,
            });
        }
        // Add per-provider routes from endpoints cache
        if supports_openrouter_provider_features && let Some((ref endpoints, _)) = cached {
            stats.endpoint_cache_hits += 1;
            let stale_suffix = age_str.as_deref().unwrap_or("");
            for ep in endpoints {
                stats.endpoint_routes += 1;
                routes.push(build_openrouter_endpoint_route(
                    &model,
                    ep,
                    has_openrouter,
                    Some(stale_suffix),
                ));
            }
        }
    }

    // A direct OpenAI-compatible runtime (NVIDIA NIM, Groq, etc.) shares the
    // OpenRouter/OpenAI-compatible transport, but it is a distinct profile
    // from standard OpenRouter. Keep standard OpenRouter's catalog scoped to
    // the `openrouter` cache namespace so `/model` can switch back to it
    // without relabeling OpenRouter models as the active direct profile.
    if !supports_openrouter_provider_features && standard_openrouter_profile_configured() {
        // The shared OpenRouter/OpenAI-compatible slot is occupied by a direct
        // profile (e.g. NVIDIA NIM), so standard OpenRouter is never the active
        // provider and its `openrouter` namespace catalog is never refreshed by
        // the normal active-provider path. The background catalog scheduler
        // keeps that namespace fresh (issue #292); rendering only reads it.
        routes.extend(configured_standard_openrouter_profile_routes());
    }
}

/// Claude/OpenAI models reachable via OpenRouter as alternative routes.
pub(super) fn append_openrouter_alternative_routes(
    routes: &mut Vec<ModelRoute>,
    stats: &mut OpenRouterRouteStats,
) {
    for model in known_anthropic_model_ids() {
        let or_model = format!("anthropic/{}", model);
        if let Some((endpoints, _)) = openrouter::load_endpoints_disk_cache_public(&or_model) {
            stats.endpoint_cache_hits += 1;
            for ep in &endpoints {
                stats.endpoint_routes += 1;
                routes.push(build_openrouter_endpoint_route(&model, ep, true, None));
            }
        } else if openrouter::standard_catalog_lists_model(&or_model) != Some(false) {
            routes.push(build_openrouter_fallback_provider_route(
                &model,
                &or_model,
                "Anthropic",
            ));
        }
    }

    for model in ALL_OPENAI_MODELS {
        let or_model = format!("openai/{}", model);
        if let Some((endpoints, _)) = openrouter::load_endpoints_disk_cache_public(&or_model) {
            stats.endpoint_cache_hits += 1;
            for ep in &endpoints {
                stats.endpoint_routes += 1;
                routes.push(build_openrouter_endpoint_route(model, ep, true, None));
            }
        } else if openrouter::standard_catalog_lists_model(&or_model) != Some(false) {
            // Skip fallback routes for models OpenRouter definitively does not
            // serve (e.g. openai/gpt-5.3-codex-spark) so the picker never
            // offers a route that would 400 at request time.
            routes.push(build_openrouter_fallback_provider_route(
                model, &or_model, "OpenAI",
            ));
        }
    }
}
