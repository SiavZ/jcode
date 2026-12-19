// Purpose: Construct a local picker view and expand saved Claude and OpenAI account routes.
// Invariants: Keep API keys distinct, qualify OAuth methods by label and surface login or cooldown details without probing the network.
// Outbound module/file tree:
// crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/provider/routing.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/full.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// └── crates/jcode-base/src/provider/tests/anthropic_scopes.rs
use super::*;

/// Build the fast local route snapshot used by the TUI model picker while the
/// full provider catalog is hydrating.
///
/// This intentionally lives in the provider layer rather than the TUI so auth,
/// provider, and catalog policy have one source of truth. The TUI should only
/// group, sort, and render the returned routes.
pub fn simplified_model_routes_for_picker(
    current_provider_name: &str,
    current_model: &str,
    display_models: impl IntoIterator<Item = String>,
) -> Vec<ModelRoute> {
    let auth = AuthStatus::check_fast();
    let gemini_method = auth
        .gemini_credential
        .unwrap_or(jcode_provider_core::ResolvedCredential::Oauth)
        .gemini_api_method();
    let mut routes = Vec::new();

    for model in display_models {
        if jcode_provider_core::is_chatgpt_web_model(&model) {
            routes.push(chatgpt_web_route_for_model(&model));
            continue;
        }
        if !model.contains('/') && provider_for_model(&model) == Some("openai") {
            // Platform-API-only GPT Pro models: never advertise an OAuth route.
            if jcode_provider_core::is_openai_api_only_pro_model(&model) {
                routes.push(ModelRoute {
                    catalog_metadata: None,
                    model: model.clone(),
                    provider: "OpenAI".to_string(),
                    api_method: "openai-api-key".to_string(),
                    available: auth.openai_has_api_key,
                    detail: if auth.openai_has_api_key {
                        String::new()
                    } else {
                        "requires OPENAI_API_KEY".to_string()
                    },
                    usage: None,
                    cheapness: None,
                });
                continue;
            }
            if auth.openai_has_oauth {
                routes.push(ModelRoute {
                    catalog_metadata: None,
                    model: model.clone(),
                    provider: "OpenAI".to_string(),
                    api_method: "openai-oauth".to_string(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                });
            }
            if auth.openai_has_api_key {
                routes.push(ModelRoute {
                    catalog_metadata: None,
                    model: model.clone(),
                    provider: "OpenAI".to_string(),
                    api_method: "openai-api-key".to_string(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                });
            }
            if auth.openai == AuthState::NotConfigured {
                routes.push(ModelRoute {
                    catalog_metadata: None,
                    model,
                    provider: "OpenAI".to_string(),
                    api_method: "openai-oauth".to_string(),
                    available: false,
                    detail: "no credentials".to_string(),
                    usage: None,
                    cheapness: None,
                });
            }
            continue;
        }

        let (provider, api_method, available, detail) =
            if crate::provider::bedrock::BedrockProvider::is_bedrock_model_id(&model) {
                (
                    "AWS Bedrock".to_string(),
                    "bedrock".to_string(),
                    auth.bedrock != AuthState::NotConfigured,
                    if auth.bedrock == AuthState::NotConfigured {
                        "no Bedrock credentials or region; run /login bedrock".to_string()
                    } else {
                        String::new()
                    },
                )
            } else if model.contains('/') {
                (
                    "auto".to_string(),
                    "openrouter".to_string(),
                    auth.openrouter != AuthState::NotConfigured,
                    "simplified catalog".to_string(),
                )
            } else {
                match provider_for_model(&model) {
                    Some("claude") => {
                        append_simplified_anthropic_model_routes(&mut routes, model, &auth);
                        continue;
                    }
                    Some("openai") => unreachable!("OpenAI models are handled above"),
                    Some("gemini") => (
                        "Gemini".to_string(),
                        gemini_method.to_string(),
                        auth.gemini != AuthState::NotConfigured,
                        String::new(),
                    ),
                    Some("cursor") => (
                        "Cursor".to_string(),
                        "cursor".to_string(),
                        auth.cursor != AuthState::NotConfigured,
                        String::new(),
                    ),
                    Some("openrouter") => (
                        "auto".to_string(),
                        "openrouter".to_string(),
                        auth.openrouter != AuthState::NotConfigured,
                        "simplified catalog".to_string(),
                    ),
                    Some(other) => (other.to_string(), other.to_string(), true, String::new()),
                    None => (
                        current_provider_name.to_string(),
                        "current".to_string(),
                        true,
                        String::new(),
                    ),
                }
            };

        routes.push(ModelRoute {
            catalog_metadata: None,
            model,
            provider,
            api_method,
            available,
            detail,
            usage: None,
            cheapness: None,
        });
    }

    for model in crate::provider::chatgpt_web::cached_models() {
        if !routes
            .iter()
            .any(|route| route.model == model.model && route.api_method == "chatgpt-web")
        {
            routes.push(build_chatgpt_web_route(
                &model.model,
                model.available,
                model.detail,
            ));
        }
    }
    if routes.is_empty() && jcode_provider_core::is_chatgpt_web_model(current_model) {
        routes.push(chatgpt_web_route_for_model(current_model));
    }
    if routes.is_empty() && !current_model.is_empty() && current_model != "unknown" {
        routes.push(ModelRoute {
            catalog_metadata: None,
            model: current_model.to_string(),
            provider: current_provider_name.to_string(),
            api_method: "current".to_string(),
            available: true,
            detail: "simplified catalog".to_string(),
            usage: None,
            cheapness: None,
        });
    }

    expand_saved_account_routes(routes)
}

/// Replace implicit OAuth routes with every saved account's own catalog.
/// API-key and other provider routes stay unchanged. The account-qualified API
/// method is carried through RPC, deduplication, selection, and restoration.
pub(super) fn expand_saved_account_routes(mut routes: Vec<ModelRoute>) -> Vec<ModelRoute> {
    let claude = match crate::auth::claude::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot expand saved claude account routes: {error}"
            ));
            Vec::new()
        }
    };
    let openai = match crate::auth::codex::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot expand saved openai account routes: {error}"
            ));
            Vec::new()
        }
    };
    if !claude.is_empty() {
        routes.retain(|route| route.api_method != "claude-oauth");
        // Auth and disk-catalog reads are account facts, not model facts.
        let active_label = crate::auth::claude::active_account_label();
        let now = chrono::Utc::now().timestamp_millis();
        // CLI-mode accounts are listed as Claude Code routes instead.
        let cli = crate::auth::claude_code::settings();
        for account in claude {
            if cli.routes_jcode_account(&account.label) {
                continue;
            }
            let scope = format!("oauth::{}", account.label);
            let cached_models = crate::provider::cached_anthropic_model_ids_for_scope(&scope);
            let cached = cached_models.is_some();
            let pro_plan = account
                .subscription_type
                .as_deref()
                .is_some_and(|plan| plan.eq_ignore_ascii_case("pro"));
            let is_active = active_label.as_deref() == Some(account.label.as_str());
            let extra_usage_allowed = if is_active {
                crate::usage::has_extra_usage()
            } else {
                cached
            };
            let has_access = !account.access.is_empty();
            let has_refresh = !account.refresh.is_empty()
                && !crate::auth::refresh_state::refresh_token_is_known_rejected(
                    "claude",
                    &account.refresh,
                );
            let expired = account.expires <= now;
            let models = cached_models
                .unwrap_or_else(|| crate::provider::known_anthropic_model_ids_for_scope(&scope));
            for model in models {
                let (available, detail) = if model.ends_with("[1m]") && !extra_usage_allowed {
                    (false, "requires extra usage".to_string())
                } else if !cached && model.contains("opus") && pro_plan {
                    (false, "requires Max subscription".to_string())
                } else {
                    (true, String::new())
                };
                let mut route = build_anthropic_oauth_route(&model, available, detail);
                apply_saved_account_status(
                    &mut route,
                    "claude",
                    &account.label,
                    has_access,
                    has_refresh,
                    expired,
                );
                qualify_saved_account_route(&mut route, &account.label, account.email.as_deref());
                routes.push(route);
            }
        }
    }
    if !openai.is_empty() {
        routes.retain(|route| route.api_method != "openai-oauth");
        for account in openai {
            for model in known_openai_model_ids_for_scope(&account.label) {
                if !is_listable_model_name(&model)
                    || jcode_provider_core::is_chatgpt_web_model(&model)
                    || jcode_provider_core::is_openai_api_only_pro_model(&model)
                {
                    continue;
                }
                let availability = model_availability_for_scope(&account.label, &model);
                let mut route = build_openai_oauth_route(
                    &model,
                    availability.state != AccountModelAvailabilityState::Unavailable,
                    format_account_model_availability_detail(&availability).unwrap_or_default(),
                );
                apply_saved_account_status(
                    &mut route,
                    "openai",
                    &account.label,
                    !account.access_token.is_empty(),
                    !account.refresh_token.is_empty(),
                    account
                        .expires_at
                        .is_some_and(|expires| expires <= chrono::Utc::now().timestamp_millis()),
                );
                qualify_saved_account_route(&mut route, &account.label, account.email.as_deref());
                routes.push(route);
            }
        }
    }
    dedupe_model_routes(routes)
}

pub(super) fn apply_saved_account_status(
    route: &mut ModelRoute,
    provider: &str,
    label: &str,
    has_access: bool,
    has_refresh: bool,
    expired: bool,
) {
    let status = if (!has_access || expired) && !has_refresh {
        route.available = false;
        Some("saved login expired or missing credentials; run /login".to_string())
    } else if let Some(detail) =
        crate::provider::models::provider_unavailability_detail_for_account_label(
            provider,
            Some(label),
        )
    {
        route.available = false;
        Some(detail)
    } else if expired {
        Some("expired access token; refresh on selection".to_string())
    } else {
        None
    };
    if let Some(status) = status {
        route.detail = if route.detail.is_empty() {
            status
        } else {
            format!("{} · {status}", route.detail)
        };
    }
}

fn qualify_saved_account_route(route: &mut ModelRoute, label: &str, email: Option<&str>) {
    route.api_method = format!("{}@{label}", route.api_method);
    let identity = format!(
        "account {}",
        crate::auth::account_store::masked_account_name(email)
    );
    route.detail = if route.detail.is_empty() {
        identity
    } else {
        format!("{identity} · {}", route.detail)
    };
}

pub fn append_simplified_anthropic_model_routes(
    routes: &mut Vec<ModelRoute>,
    model: impl Into<String>,
    auth: &AuthStatus,
) {
    let model = model.into();
    for (oauth, configured) in [
        (false, auth.anthropic.has_api_key),
        (true, auth.anthropic.has_oauth),
    ] {
        // Keep both routes discoverable even before credentials are configured.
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
        routes.push(ModelRoute {
            catalog_metadata: None,
            model: model.clone(),
            provider: "Anthropic".to_string(),
            api_method: if oauth { "claude-oauth" } else { "claude-api" }.to_string(),
            available,
            detail,
            usage: None,
            cheapness: None,
        });
    }
}
