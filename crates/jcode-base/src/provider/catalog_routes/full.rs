// Purpose: Collect runtime routes, schedule native catalog updates and report per-provider route counts.
// Invariants: Combine direct and fallback transports before deduplication and expand saved account identities on the final result.
// Outbound module/file tree:
// crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/openrouter.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes_claude_code.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/registry.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// └── crates/jcode-base/src/provider/catalog_routes.rs
use super::*;

/// Build the full multi-provider route catalog.
///
/// Orchestration only: each provider family contributes routes through its
/// own `append_*_routes` builder below, so provider-specific policy stays in
/// one place per provider instead of one 400-line function.
pub(in crate::provider) fn multiprovider_model_routes(provider: &MultiProvider) -> Vec<ModelRoute> {
    let routes_started = std::time::Instant::now();
    provider.spawn_anthropic_catalog_refresh_if_needed();
    provider.spawn_openai_catalog_refresh_if_needed();

    let mut routes = Vec::new();
    let mut openrouter_stats = OpenRouterRouteStats::default();

    let has_oauth = crate::auth::claude::load_credentials().is_ok();
    let has_api_key = crate::provider::anthropic::has_anthropic_api_key();
    let openai_auth = crate::auth::AuthStatus::check_fast();

    append_anthropic_routes(provider, &mut routes, has_oauth, has_api_key);
    append_openai_routes(provider, &mut routes, &openai_auth);
    for model in crate::provider::chatgpt_web::cached_models() {
        routes.push(build_chatgpt_web_route(
            &model.model,
            model.available,
            model.detail,
        ));
    }
    let added_direct_openai_compatible_routes =
        append_openai_compatible_profile_routes(provider, &mut routes);
    append_copilot_routes(provider, &mut routes);
    append_gemini_routes(provider, &mut routes);
    append_antigravity_routes(provider, &mut routes);
    append_cursor_routes(provider, &mut routes);
    append_claude_code_routes(provider, &mut routes);
    append_bedrock_routes(provider, &mut routes);

    let has_openrouter_transport = provider.openrouter_provider().is_some();
    let has_openrouter_provider_features = provider
        .openrouter_provider()
        .map(|openrouter| openrouter.supports_provider_routing_features())
        .unwrap_or(false);
    append_openrouter_routes(provider, &mut routes, &mut openrouter_stats);

    if !has_openrouter_transport && !added_direct_openai_compatible_routes {
        // OpenRouter not configured - show a placeholder as unavailable.
        routes.push(ModelRoute {
            catalog_metadata: None,
            model: "openrouter models".to_string(),
            provider: "—".to_string(),
            api_method: "openrouter".to_string(),
            available: false,
            detail: "OPENROUTER_API_KEY not set".to_string(),
            usage: None,
            cheapness: None,
        });
    }

    if has_openrouter_provider_features {
        append_openrouter_alternative_routes(&mut routes, &mut openrouter_stats);
    }

    let total_ms = routes_started.elapsed().as_millis();
    if total_ms >= 250 || jcode_env::var("JCODE_LOG_MODEL_PICKER_TIMING").is_ok() {
        crate::logging::info(&format!(
            "[TIMING] model_routes: routes={}, openrouter_configured={}, openrouter_models={}, openrouter_endpoint_cache_hits={}, openrouter_endpoint_routes={}, openrouter_scheduled_endpoint_refreshes={}, total={}ms",
            routes.len(),
            has_openrouter_provider_features,
            openrouter_stats.models,
            openrouter_stats.endpoint_cache_hits,
            openrouter_stats.endpoint_routes,
            openrouter_stats.scheduled_endpoint_refreshes,
            total_ms,
        ));
    }

    let routes_before_filter = routes.len();

    // Drop obviously non-chat models (embeddings, speech, rerankers, etc.) that
    // some providers (Bedrock, OpenAI-compatible profiles like NVIDIA NIM / FPT
    // / Chutes) dump wholesale into their catalogs. Without this the picker is
    // flooded with hundreds of unusable entries.
    routes.retain(|route| is_listable_model_name(&route.model));

    let mut routes = dedupe_model_routes(routes);

    // Structured, always-on summary of catalog route building. This is the
    // single most useful line for the recurring "model picker empty / only
    // OpenAI+Anthropic appear / configured provider's models missing" reports
    // (issues #292, #268, #312, #304): it records which credentials were
    // detected and how many routes each provider contributed, so a shared log
    // explains exactly why a model was or was not offered. No secrets here.
    log_model_routes_summary(
        "build",
        &routes,
        routes_before_filter,
        has_oauth,
        has_api_key,
        openai_auth.openai_has_oauth,
        openai_auth.openai_has_api_key,
        has_openrouter_provider_features,
        has_openrouter_provider_features,
        added_direct_openai_compatible_routes,
        total_ms,
    );

    if let Some(grok) = ProviderRegistry::new(provider).compatible_profile(GROK_BUILD_PROFILE_ID) {
        for mut route in grok.model_routes() {
            route.model = format!("grok-build:{}", route.model);
            route.provider = "Grok Build".to_string();
            route.api_method = "grok-build-acp".to_string();
            if !routes.iter().any(|existing| {
                existing.model == route.model && existing.api_method == route.api_method
            }) {
                routes.push(route);
            }
        }
    }
    expand_saved_account_routes(routes)
}

/// Count routes per provider label (lowercased, spaces removed) so the catalog
/// summary log shows where the picker entries came from.
fn provider_route_counts(routes: &[ModelRoute]) -> std::collections::BTreeMap<String, usize> {
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for route in routes {
        let key = route.provider.trim().to_ascii_lowercase().replace(' ', "_");
        let key = if key.is_empty() {
            "unknown".to_string()
        } else {
            key
        };
        *counts.entry(key).or_insert(0) += 1;
    }
    counts
}

/// Emit a structured, non-secret summary of model-route building. Callers pass
/// the credential-detection flags they already computed so the log explains why
/// each provider's routes were or were not produced.
#[allow(clippy::too_many_arguments)]
fn log_model_routes_summary(
    phase: &str,
    routes: &[ModelRoute],
    routes_before_filter: usize,
    anthropic_oauth: bool,
    anthropic_api_key: bool,
    openai_oauth: bool,
    openai_api_key: bool,
    has_openrouter: bool,
    openrouter_provider_features: bool,
    direct_openai_compatible: bool,
    total_ms: u128,
) {
    let available = routes.iter().filter(|route| route.available).count();
    let per_provider = provider_route_counts(routes)
        .into_iter()
        .map(|(provider, count)| format!("{provider}:{count}"))
        .collect::<Vec<_>>()
        .join(",");

    crate::logging::event_info(
        "model_routes_summary",
        vec![
            ("phase", phase.to_string()),
            ("routes_total", routes.len().to_string()),
            ("routes_available", available.to_string()),
            ("routes_before_filter", routes_before_filter.to_string()),
            (
                "routes_dropped",
                routes_before_filter
                    .saturating_sub(routes.len())
                    .to_string(),
            ),
            ("anthropic_oauth", anthropic_oauth.to_string()),
            ("anthropic_api", anthropic_api_key.to_string()),
            ("openai_oauth", openai_oauth.to_string()),
            ("openai_api", openai_api_key.to_string()),
            ("openrouter_configured", has_openrouter.to_string()),
            (
                "openrouter_provider_features",
                openrouter_provider_features.to_string(),
            ),
            (
                "direct_openai_compatible",
                direct_openai_compatible.to_string(),
            ),
            ("by_provider", per_provider),
            ("build_ms", total_ms.to_string()),
        ],
    );
}
