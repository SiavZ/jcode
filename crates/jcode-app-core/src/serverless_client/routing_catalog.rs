// Purpose: Preserve the routing catalog implementation in bounded source parts.
//! Local catalog snapshots projected onto the accounts actually uploaded to the
//! gateway. A vault account is a credential route, never a model identifier.
use super::ServerlessGatewayProvider;
use crate::provider::{self, ModelRoute};

pub(super) fn routes(keys: &[String]) -> Vec<ModelRoute> {
    build_with_health(keys, models_for_key, |key| {
        let (exhausted, _, cooldown) = super::routing_manifest::account_status(key);
        !exhausted
            && cooldown.is_none_or(|until| until <= chrono::Utc::now().timestamp_millis() as u64)
    })
}

/// Bootstrap from the uploaded slot ordering, never from the current global
/// login. A legacy/unlabelled OAuth key cannot identify an account, so leave
/// that route unbound rather than silently choosing a different saved login.
pub(super) fn initial_selection(provider: &str, keys: &[String]) -> super::exact_route::Selection {
    let configured = crate::config::config().provider.default_model.clone();
    let catalog = |keys: &[String]| build(keys, models_for_key);
    configured_default_selection(configured.as_deref(), keys, catalog)
        .unwrap_or_else(|| initial_selection_with(provider, keys, catalog))
}

/// Honor the user's configured `[provider] default_model` at bootstrap so the
/// session starts on it instead of flashing the grant provider's default and
/// then being re-routed by the client.
fn configured_default_selection(
    configured: Option<&str>,
    keys: &[String],
    catalog: impl Fn(&[String]) -> Vec<ModelRoute>,
) -> Option<super::exact_route::Selection> {
    let configured = configured.map(str::trim).filter(|m| !m.is_empty())?;
    keys.iter().find_map(|key| {
        let provider = match key.split(':').next() {
            Some("claude" | "anthropic-api") => "anthropic",
            Some("openai" | "openai-api") => "openai",
            _ => return None,
        };
        if matches!(key.as_str(), "claude" | "openai") {
            return None;
        }
        let method = ServerlessGatewayProvider::pool_key_to_api_method(key);
        if key.contains(':') && jcode_provider_core::oauth_account_label(&method).is_none() {
            return None;
        }
        let routes = catalog(std::slice::from_ref(key));
        let route = routes
            .iter()
            .find(|route| route.model == configured && route.available)?;
        Some(super::exact_route::Selection {
            provider: provider.to_owned(),
            allow_account_failover: true,
            reasoning_effort: None,
            route: Some(jcode_serverless::gateway::TurnRoute {
                model: route.model.clone(),
                api_method: Some(method),
            }),
        })
    })
}

fn initial_selection_with(
    provider: &str,
    keys: &[String],
    catalog: impl Fn(&[String]) -> Vec<ModelRoute>,
) -> super::exact_route::Selection {
    let selection = super::exact_route::Selection::new(provider.to_owned());
    let Some(primary) = keys.iter().find(|key| {
        matches!(
            (provider, key.split(':').next()),
            ("anthropic", Some("claude" | "anthropic-api"))
                | ("openai", Some("openai" | "openai-api"))
        )
    }) else {
        return selection;
    };
    if matches!(primary.as_str(), "claude" | "openai") {
        return selection;
    }
    let method = ServerlessGatewayProvider::pool_key_to_api_method(primary);
    if primary.contains(':') && jcode_provider_core::oauth_account_label(&method).is_none() {
        return selection;
    }
    let routes = catalog(std::slice::from_ref(primary));
    let preferred = if provider == "openai" {
        jcode_provider_core::DEFAULT_OPENAI_MODEL
    } else {
        jcode_provider_core::DEFAULT_CLAUDE_MODEL
    };
    let route = routes
        .iter()
        .find(|route| route.model == preferred && route.available)
        .or_else(|| routes.iter().find(|route| route.available));
    let Some(route) = route else {
        return selection;
    };
    super::exact_route::Selection {
        provider: provider.to_owned(),
        allow_account_failover: true,
        reasoning_effort: None,
        route: Some(jcode_serverless::gateway::TurnRoute {
            model: route.model.clone(),
            api_method: Some(method),
        }),
    }
}

/// Refresh the same local credential-scoped catalogs used by the native
/// providers. Discovery does not mutate the session's remote account/model pin.
pub(super) async fn refresh(keys: &[String], force: bool) -> anyhow::Result<()> {
    use futures::{FutureExt, StreamExt, stream};
    let mut seen = std::collections::HashSet::new();
    let keys: Vec<_> = keys
        .iter()
        .filter(|key| seen.insert((*key).clone()))
        .cloned()
        .collect();
    let jobs: Vec<futures::future::BoxFuture<'static, Result<(), String>>> = keys
        .into_iter()
        .map(|key| {
            async move {
                tokio::time::timeout(std::time::Duration::from_secs(30), refresh_key(&key, force))
                    .await
                    .map_err(anyhow::Error::from)
                    .and_then(|result| result)
                    .map_err(|error| format!("{key}: {error}"))
            }
            .boxed()
        })
        .collect();
    let mut jobs = stream::iter(jobs).buffer_unordered(2);
    let mut failures = Vec::new();
    while let Some(result) = jobs.next().await {
        if let Err(error) = result {
            failures.push(error);
        }
    }
    anyhow::ensure!(
        failures.is_empty(),
        "Remote route catalog refresh failed: {}",
        failures.join(" | ")
    );
    Ok(())
}

async fn refresh_key(key: &str, force: bool) -> anyhow::Result<()> {
    let (base, label) = key
        .split_once(':')
        .map_or((key, None), |(base, label)| (base, Some(label)));
    match base {
        "claude" | "anthropic-api" => {
            let oauth = base == "claude";
            let scope = if oauth {
                label
                    .map(|label| format!("oauth::{label}"))
                    .unwrap_or_else(|| provider::anthropic_catalog_scope_for_route(true))
            } else {
                provider::anthropic_catalog_scope_for_route(false)
            };
            if !force && !provider::should_refresh_anthropic_model_catalog_for_scope(&scope) {
                return Ok(());
            }
            let catalog = if oauth {
                let credential = match label {
                    Some(label) => crate::auth::claude::load_credentials_for_account(label)?,
                    None => crate::auth::claude::load_credentials()?,
                };
                provider::fetch_anthropic_model_catalog_oauth(&credential.access_token).await?
            } else {
                provider::fetch_anthropic_model_catalog(
                    &provider::anthropic::load_anthropic_api_key()?,
                )
                .await?
            };
            anyhow::ensure!(
                !catalog.available_models.is_empty(),
                "catalog returned no models"
            );
            provider::persist_anthropic_model_catalog_for_scope(&scope, &catalog);
            provider::populate_anthropic_models_for_scope(&scope, catalog.available_models);
            provider::populate_context_limits(catalog.context_limits);
        }
        "openai" | "openai-api" => {
            let oauth = base == "openai";
            let oauth_scope = oauth.then(|| {
                label
                    .map(str::to_owned)
                    .unwrap_or_else(|| provider::openai_catalog_scope_for_credential(true, ""))
            });
            if let Some(scope) = &oauth_scope {
                // A disk cache hit populates the in-memory freshness state.
                drop(provider::cached_openai_model_ids_for_scope(scope));
                if !force && !provider::should_refresh_openai_model_catalog_for_scope(scope) {
                    return Ok(());
                }
            }
            let token = if oauth {
                match label {
                    Some(label) => crate::auth::codex::load_credentials_for_account(label)?,
                    None => crate::auth::codex::load_oauth_credentials()?,
                }
                .access_token
            } else {
                crate::provider_catalog::load_api_key_from_env_or_config(
                    "OPENAI_API_KEY",
                    "openai.env",
                )
                .ok_or_else(|| anyhow::anyhow!("OpenAI API credential unavailable for discovery"))?
            };
            let scope = oauth_scope
                .unwrap_or_else(|| provider::openai_catalog_scope_for_credential(false, &token));
            drop(provider::cached_openai_model_ids_for_scope(&scope));
            if !force && !provider::should_refresh_openai_model_catalog_for_scope(&scope) {
                return Ok(());
            }
            let catalog = if oauth {
                provider::fetch_openai_model_catalog(&token).await?
            } else {
                provider::fetch_openai_api_key_model_catalog(&token).await?
            };
            anyhow::ensure!(
                !catalog.available_models.is_empty(),
                "catalog returned no models"
            );
            provider::persist_openai_model_catalog_for_scope(&scope, &catalog);
            provider::populate_account_models_for_scope(&scope, catalog.available_models);
            provider::populate_context_limits(catalog.context_limits);
        }
        _ => {}
    }
    Ok(())
}

fn models_for_key(key: &str) -> Vec<String> {
    let (base, label) = key
        .split_once(':')
        .map_or((key, None), |(b, l)| (b, Some(l)));
    match base {
        "claude" => {
            let scope = label
                .map(|label| format!("oauth::{label}"))
                .unwrap_or_else(|| provider::anthropic_catalog_scope_for_route(true));
            provider::known_anthropic_model_ids_for_scope(&scope)
        }
        "anthropic-api" => provider::known_anthropic_model_ids_for_scope(
            &provider::anthropic_catalog_scope_for_route(false),
        ),
        "openai" => {
            let scope = label
                .map(str::to_owned)
                .unwrap_or_else(|| provider::openai_catalog_scope_for_credential(true, ""));
            provider::cached_openai_model_ids_for_scope(&scope)
                .unwrap_or_else(|| {
                    provider::ALL_OPENAI_MODELS
                        .iter()
                        .map(|m| (*m).to_owned())
                        .collect()
                })
                .into_iter()
                .filter(|model| !jcode_provider_core::is_openai_api_only_pro_model(model))
                .collect()
        }
        "openai-api" => {
            let key = crate::provider_catalog::load_api_key_from_env_or_config(
                "OPENAI_API_KEY",
                "openai.env",
            );
            key.and_then(|key| {
                provider::cached_openai_model_ids_for_scope(
                    &provider::openai_catalog_scope_for_credential(false, &key),
                )
            })
            .unwrap_or_else(|| {
                provider::ALL_OPENAI_MODELS
                    .iter()
                    .map(|m| (*m).to_owned())
                    .collect()
            })
        }
        // Do not fabricate a model from a provider name when its catalog is
        // unavailable. Other native catalogs can be projected here when wired.
        _ => Vec::new(),
    }
}

fn build(keys: &[String], models: impl Fn(&str) -> Vec<String>) -> Vec<ModelRoute> {
    build_with_health(keys, models, |_| true)
}

fn build_with_health(
    keys: &[String],
    models: impl Fn(&str) -> Vec<String>,
    ready: impl Fn(&str) -> bool,
) -> Vec<ModelRoute> {
    let mut seen = std::collections::HashSet::new();
    keys.iter()
        .flat_map(|key| {
            let available = ready(key);
            let method = ServerlessGatewayProvider::pool_key_to_api_method(key);
            let display = ServerlessGatewayProvider::pool_key_display(key);
            models(key).into_iter().map(move |model| ModelRoute {
                catalog_metadata: None,
                model,
                provider: display.clone(),
                api_method: method.clone(),
                available,
                detail: format!("serverless: {display}"),
                cheapness: None,
                usage: None,
            })
        })
        .filter(|route| provider::is_listable_model_name(&route.model))
        .filter(|route| {
            !route.api_method.starts_with("openai-oauth")
                || !jcode_provider_core::is_openai_api_only_pro_model(&route.model)
        })
        .filter(|route| seen.insert((route.model.clone(), route.api_method.clone())))
        .collect()
}

include!("routing_catalog_part_01.rs");
