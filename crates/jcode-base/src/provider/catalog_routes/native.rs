// Purpose: Append credential-specific Claude and OpenAI routes alongside installed native runtimes.
// Invariants: Use each credential's catalog scope. Keep unconfigured routes distinguishable from available models.
// Outbound module/file tree:
// crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider/copilot.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// └── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
use super::*;

/// Anthropic models via OAuth and/or API key.
pub(in crate::provider) fn append_anthropic_routes(
    _provider: &MultiProvider,
    routes: &mut Vec<ModelRoute>,
    has_oauth: bool,
    has_api_key: bool,
) {
    for (oauth, configured) in [(false, has_api_key), (true, has_oauth)] {
        let scope = crate::provider::anthropic_catalog_scope_for_route(oauth);
        for model in crate::provider::known_anthropic_model_ids_for_scope(&scope) {
            let (available, detail) = if !configured {
                (
                    false,
                    if oauth {
                        "no Claude login"
                    } else {
                        "no API key"
                    }
                    .to_string(),
                )
            } else if oauth {
                anthropic_oauth_route_availability(&model)
            } else {
                anthropic_api_key_route_availability(&model)
            };
            if oauth {
                routes.push(build_anthropic_oauth_route(&model, available, detail));
            } else {
                routes.push(ModelRoute {
                    catalog_metadata: None,
                    model: model.clone(),
                    provider: "Anthropic".to_string(),
                    api_method: "claude-api".to_string(),
                    available,
                    detail,
                    usage: None,
                    cheapness: cheapness_for_route(&model, "Anthropic", "claude-api"),
                });
            }
        }
    }
}

/// OpenAI models via OAuth and/or API key, with per-account availability.
///
/// The ChatGPT/Codex OAuth catalog and the platform API-key catalog list
/// different models, so each route is offered only for models in its own
/// credential's catalog and judged against that catalog's availability. Using
/// one shared list advertised API-only models under OAuth (and vice versa),
/// and the switch then failed against the other credential's catalog.
pub(super) fn append_openai_routes(
    provider: &MultiProvider,
    routes: &mut Vec<ModelRoute>,
    openai_auth: &crate::auth::AuthStatus,
) {
    let has_runtime = provider.openai_provider().is_some();
    let oauth_scope = crate::provider::openai_catalog_scope_for_credential(true, "");
    let api_scope =
        crate::provider_catalog::load_api_key_from_env_or_config("OPENAI_API_KEY", "openai.env")
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty())
            .map(|key| crate::provider::openai_catalog_scope_for_credential(false, &key));

    let oauth_models = known_openai_model_ids_for_scope(&oauth_scope);
    let api_models = api_scope
        .as_deref()
        .filter(|_| openai_auth.openai_has_api_key)
        .map(|scope| {
            known_openai_model_ids_for_scope(scope)
                .into_iter()
                .filter(|model| is_listable_model_name(model))
                .collect::<Vec<_>>()
        });
    let mut openai_models = if openai_auth.openai_has_oauth || api_models.is_none() {
        oauth_models.clone()
    } else {
        Vec::new()
    };
    for model in api_models.iter().flatten() {
        if !openai_models.contains(model) {
            openai_models.push(model.clone());
        }
    }

    let route_availability = |scope: &str, model: &str| -> (bool, String) {
        if !has_runtime {
            return (false, "no credentials".to_string());
        }
        let availability = model_availability_for_scope(scope, model);
        match availability.state {
            AccountModelAvailabilityState::Available => (true, String::new()),
            AccountModelAvailabilityState::Unavailable => (
                false,
                format_account_model_availability_detail(&availability)
                    .unwrap_or_else(|| "not available".to_string()),
            ),
            AccountModelAvailabilityState::Unknown => {
                let detail = format_account_model_availability_detail(&availability)
                    .unwrap_or_else(|| "availability unknown".to_string());
                (true, detail)
            }
        }
    };

    for model in openai_models {
        if jcode_provider_core::is_chatgpt_web_model(&model) {
            continue;
        }
        // GPT Pro models are platform-API-only: never offer an OAuth route
        // for them (the Codex backend rejects them for ChatGPT accounts).
        if jcode_provider_core::is_openai_api_only_pro_model(&model) {
            if openai_auth.openai_has_api_key {
                routes.push(build_openai_api_key_route(
                    &model,
                    has_runtime,
                    String::new(),
                ));
            } else {
                routes.push(build_openai_api_key_route(
                    &model,
                    false,
                    "requires OPENAI_API_KEY",
                ));
            }
            continue;
        }
        let in_oauth = oauth_models.contains(&model);
        if openai_auth.openai_has_oauth && in_oauth {
            let (available, detail) = route_availability(&oauth_scope, &model);
            routes.push(build_openai_oauth_route(&model, available, detail));
        }
        if let (Some(api_scope), Some(api_models)) = (api_scope.as_deref(), api_models.as_ref())
            && api_models.contains(&model)
        {
            let (available, detail) = route_availability(api_scope, &model);
            routes.push(build_openai_api_key_route(&model, available, detail));
        }
        if !openai_auth.openai_has_oauth && !openai_auth.openai_has_api_key {
            let (_, detail) = route_availability(&oauth_scope, &model);
            routes.push(build_openai_oauth_route(&model, false, detail));
        }
    }
}

/// GitHub Copilot models, or a placeholder when credentials exist but the
/// provider is not initialized.
pub(super) fn append_copilot_routes(provider: &MultiProvider, routes: &mut Vec<ModelRoute>) {
    if let Some(copilot) = provider.copilot_provider() {
        let copilot_models = copilot.available_models_display();
        let detail = copilot.model_catalog_detail();
        let copilot_models_empty = copilot_models.is_empty();
        for model in copilot_models {
            let mut route = build_copilot_route(&model, true, detail.clone());
            route.catalog_metadata = copilot.model_metadata(&model);
            routes.push(route);
        }
        if copilot_models_empty && copilot::has_credentials() {
            routes.push(build_copilot_route("copilot models", false, detail));
        }
    } else if copilot::has_credentials() {
        routes.push(build_copilot_route(
            "copilot models",
            false,
            "not initialized yet",
        ));
    }
}

pub(super) fn append_gemini_routes(provider: &MultiProvider, routes: &mut Vec<ModelRoute>) {
    if let Some(gemini) = provider.gemini_provider() {
        let credential = gemini
            .active_resolved_credential()
            .unwrap_or_else(crate::auth::gemini::resolved_credential);
        for model in gemini.available_models_display() {
            routes.push(ModelRoute {
                catalog_metadata: None,
                model,
                provider: "Gemini".to_string(),
                api_method: credential.gemini_api_method().to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            });
        }
    }
}

pub(super) fn append_antigravity_routes(provider: &MultiProvider, routes: &mut Vec<ModelRoute>) {
    if let Some(antigravity) = provider.antigravity_provider() {
        routes.extend(antigravity.model_routes());
    }
}

pub(super) fn append_cursor_routes(provider: &MultiProvider, routes: &mut Vec<ModelRoute>) {
    if let Some(cursor) = provider.cursor_provider() {
        for model in cursor.available_models_display() {
            routes.push(ModelRoute {
                catalog_metadata: None,
                model,
                provider: "Cursor".to_string(),
                api_method: "cursor".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            });
        }
    }
}

/// AWS Bedrock models and inference profiles, including the
/// credentials-configured-but-uninitialized case.
pub(super) fn append_bedrock_routes(provider: &MultiProvider, routes: &mut Vec<ModelRoute>) {
    if let Some(bedrock) = provider.bedrock_provider() {
        routes.extend(bedrock.model_routes());
    } else if bedrock::BedrockProvider::has_credentials() {
        let bedrock = bedrock::BedrockProvider::new();
        routes.extend(bedrock.model_routes().into_iter().map(|mut route| {
            if route.detail.trim().is_empty() {
                route.detail =
                    "credentials configured; provider will initialize on selection".to_string();
            }
            route
        }));
    }
}
