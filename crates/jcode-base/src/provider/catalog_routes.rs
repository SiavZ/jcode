// Purpose: Build browser and named profile entries and expose full, simplified and remote route builders.
// Invariants: Require chat-capable text input on named profiles and deduplicate by model plus API method.
// Outbound module/file tree:
// crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/openrouter.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes_claude_code.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/provider/catalog_routes/openrouter.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes/profile_tests.rs
// ├── crates/jcode-base/src/provider/catalog_routes_claude_code.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_tests.rs
// ├── crates/jcode-base/src/provider/exports.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog/profile_env.rs
// ├── crates/jcode-base/src/provider_catalog/static_models.rs
// └── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
#[path = "catalog_routes_claude_code.rs"]
mod claude_code_routes;
use crate::auth::{AuthState, AuthStatus};
use claude_code_routes::append_claude_code_routes;
pub use claude_code_routes::claude_code_routes_for;

use super::pricing::cheapness_for_route;
use super::{
    ALL_OPENAI_MODELS, AccountModelAvailabilityState, GROK_BUILD_PROFILE_ID, ModelRoute,
    MultiProvider, Provider, ProviderRegistry, anthropic_api_key_route_availability,
    anthropic_oauth_route_availability, bedrock, build_anthropic_oauth_route,
    build_chatgpt_web_route, build_copilot_route, build_openai_api_key_route,
    build_openai_oauth_route, build_openrouter_auto_route, build_openrouter_endpoint_route,
    build_openrouter_fallback_provider_route, configured_standard_openrouter_profile_routes,
    copilot, dedupe_model_routes, direct_openai_compatible_profile_routes,
    format_account_model_availability_detail, is_listable_model_name, known_anthropic_model_ids,
    known_openai_model_ids_for_scope, model_availability_for_account, model_availability_for_scope,
    openrouter, openrouter_catalog_model_id, provider_for_model,
    standard_openrouter_profile_configured,
};

fn chatgpt_web_route_for_model(model: &str) -> ModelRoute {
    match super::chatgpt_web::find_model(model) {
        Some(entry) => build_chatgpt_web_route(model, entry.available, entry.detail),
        None => build_chatgpt_web_route(
            model,
            false,
            "not observed in the current ChatGPT browser session",
        ),
    }
}

mod native;
#[path = "catalog_routes/openrouter.rs"]
mod openrouter_routes;
mod picker;
pub(super) use native::append_anthropic_routes;
use native::*;
use openrouter_routes::*;
#[cfg(test)]
use picker::apply_saved_account_status;
use picker::expand_saved_account_routes;
pub use picker::{append_simplified_anthropic_model_routes, simplified_model_routes_for_picker};

/// Per-build statistics for the OpenRouter section of route construction,
/// used only for the timing/summary log lines.
#[derive(Default)]
struct OpenRouterRouteStats {
    models: usize,
    endpoint_cache_hits: usize,
    endpoint_routes: usize,
    scheduled_endpoint_refreshes: usize,
}

mod full;
pub(super) use full::multiprovider_model_routes;

fn same_model_route_identity(left: &ModelRoute, right: &ModelRoute) -> bool {
    left.api_method.eq_ignore_ascii_case(&right.api_method)
        && left.model.eq_ignore_ascii_case(&right.model)
}

fn without_existing_model_routes(
    existing_routes: &[ModelRoute],
    candidate_routes: Vec<ModelRoute>,
) -> Vec<ModelRoute> {
    candidate_routes
        .into_iter()
        .filter(|candidate| {
            !existing_routes
                .iter()
                .any(|existing| same_model_route_identity(existing, candidate))
        })
        .collect()
}

pub fn named_provider_model_supports_chat(model: &crate::config::NamedProviderModelConfig) -> bool {
    model.supports_chat != Some(false)
        && (model.input.is_empty() || model.input.iter().any(|input| input == "text"))
}

/// Picker routes for one user-defined named provider profile from config.
///
/// Chat-capable static models plus the profile's `default_model` are offered;
/// generation-only and image-only models are excluded.
fn named_provider_profile_routes(
    profile_name: &str,
    profile_config: &crate::config::NamedProviderConfig,
) -> Vec<ModelRoute> {
    let mut models: Vec<String> = profile_config
        .models
        .iter()
        .filter(|model| named_provider_model_supports_chat(model))
        .map(|model| model.id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect();
    if models.is_empty()
        && let Some(default_model) = profile_config
            .default_model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .filter(|model| {
                profile_config
                    .models
                    .iter()
                    .find(|entry| entry.id.trim().eq_ignore_ascii_case(model))
                    .is_none_or(named_provider_model_supports_chat)
            })
    {
        models.push(default_model.to_string());
    }

    let api_method = format!("openai-compatible:{}", profile_name);
    let detail = if profile_config.base_url.trim().is_empty() {
        "configured provider profile".to_string()
    } else {
        profile_config.base_url.trim().to_string()
    };

    let mut routes: Vec<ModelRoute> = Vec::new();
    for model in models {
        if !is_listable_model_name(&model) || routes.iter().any(|route| route.model == model) {
            continue;
        }
        let model_config = profile_config
            .models
            .iter()
            .find(|entry| entry.id.trim().eq_ignore_ascii_case(&model));
        routes.push(ModelRoute {
            catalog_metadata: model_config.map(|model_config| jcode_provider_core::ModelMetadata {
                context_window: model_config.context_window.or_else(|| {
                    jcode_provider_core::context_limit_for_model_with_provider(
                        &model,
                        Some(profile_name),
                    )
                }),
                max_input_tokens: model_config.max_input_tokens,
                max_output_tokens: model_config.max_output_tokens,
                supports_chat: model_config.supports_chat,
                supports_thinking: model_config.supports_thinking,
                input_modalities: model_config.input.clone(),
                output_modalities: model_config.output.clone(),
                supported_endpoints: model_config.supported_endpoints.clone(),
                reasoning_efforts: model_config.reasoning_efforts.clone(),
                supports_tool_calls: model_config.supports_tool_calls,
                supports_streaming: model_config.supports_streaming,
                supports_structured_outputs: model_config.supports_structured_outputs,
                supports_image_input: (!model_config.input.is_empty())
                    .then(|| model_config.input.iter().any(|input| input == "image")),
                ..Default::default()
            }),
            model,
            provider: profile_name.to_string(),
            api_method: api_method.clone(),
            available: true,
            detail: detail.clone(),
            usage: None,
            cheapness: None,
        });
    }
    routes
}

#[path = "catalog_remote_routes.rs"]
mod remote;
pub use remote::*;
#[cfg(test)]
#[path = "catalog_routes_tests.rs"]
mod tests;
