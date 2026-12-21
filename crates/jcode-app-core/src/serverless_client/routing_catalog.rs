// Purpose: Preserve the routing catalog implementation in bounded source parts.
//! Local catalog snapshots projected onto the accounts actually uploaded to the
//! gateway. A vault account is a credential route, never a model identifier.
use super::ServerlessGatewayProvider;
use crate::provider::{self, ModelRoute};

pub(super) fn routes(keys: &[String]) -> Vec<ModelRoute> {
    let mut routes = build_with_health(keys, models_for_key, |key| {
        let (exhausted, _, cooldown) = super::routing_manifest::account_status(key);
        !exhausted
            && cooldown.is_none_or(|until| until <= chrono::Utc::now().timestamp_millis() as u64)
    });
    for route in &mut routes {
        if let Some(scope) = route.api_method.strip_prefix("openai-oauth@") {
            route.available &= !model_denied(scope, &route.model);
        }
    }
    routes
}

fn model_denied(scope: &str, model: &str) -> bool {
    provider::model_availability_for_scope(scope, model).state
        == provider::AccountModelAvailabilityState::Unavailable
}

/// Vault health is per login, not per model. If a local catalog rules out a
/// login for this model, resolve the permitted sibling here and send an exact
/// request. Otherwise the gateway could immediately rank that login first
/// again. Never persist this turn-local restriction as a manual account pin.
pub(super) fn restrict_model_denials(
    selection: &mut super::exact_route::Selection,
    keys: &[String],
) -> bool {
    if selection.provider != "openai"
        || !selection.allow_account_failover
        || selection.account_label().is_none()
    {
        return false;
    }
    let Some(route) = &selection.route else {
        return false;
    };
    if !keys
        .iter()
        .filter_map(|k| k.strip_prefix("openai:"))
        .any(|scope| model_denied(scope, &route.model))
    {
        return false;
    }
    prefer_ready_sibling(selection, keys, routes);
    true
}

/// Bootstrap from the uploaded slot ordering, never from the current global
/// login. A legacy/unlabelled OAuth key cannot identify an account, so leave
/// that route unbound rather than silently choosing a different saved login.
pub(super) fn initial_selection(provider: &str, keys: &[String]) -> super::exact_route::Selection {
    let config = &crate::config::config().provider;
    let configured =
        config
            .default_model
            .as_deref()
            .map(|model| match config.default_provider.as_deref() {
                Some(prefix)
                    if !model.contains(':')
                        && jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(
                            prefix,
                        )
                        .is_some() =>
                {
                    format!("{prefix}:{model}")
                }
                _ => model.to_owned(),
            });
    let catalog = |keys: &[String]| build(keys, models_for_key);
    // Resolve intent first. Simply hiding an unavailable account could move
    // a configured OAuth model to a paid API key or lose the configured model.
    let mut selected = configured_default_selection(configured.as_deref(), keys, catalog)
        .unwrap_or_else(|| initial_selection_with(provider, keys, catalog));
    if crate::config::config()
        .provider
        .same_provider_account_failover
    {
        prefer_ready_sibling(&mut selected, keys, routes);
    }
    selected
}

/// Preserve the gateway's normal failover source if there
/// isn't a healthy, pool-approved sibling offering exactly the same model.
fn prefer_ready_sibling(
    selected: &mut super::exact_route::Selection,
    keys: &[String],
    catalog: impl Fn(&[String]) -> Vec<ModelRoute>,
) {
    if !selected.allow_account_failover {
        return;
    }
    let Some(label) = selected.account_label() else {
        return;
    };
    let family = match selected.provider.as_str() {
        "anthropic" => "claude",
        "openai" => "openai",
        _ => return,
    };
    let source = crate::auth::account_pool::account_key(family, Some(&label));
    let Some(route) = selected.route.as_mut() else {
        return;
    };
    let supports = |key: &str| {
        catalog(&[key.to_owned()])
            .iter()
            .any(|r| r.available && r.model == route.model)
    };
    if supports(&source) {
        return;
    }
    let pool = crate::auth::account_pool::AccountPool::load();
    let siblings: Vec<_> = keys
        .iter()
        .filter(|k| k.split_once(':').is_some_and(|(base, _)| base == family))
        .map(|k| (k.clone(), true))
        .collect();
    let (members, _) = pool.partition(&siblings);
    if !members.contains(&source.as_str()) {
        return;
    }
    for key in members {
        if key == source {
            continue;
        }
        let method = ServerlessGatewayProvider::pool_key_to_api_method(key);
        if jcode_provider_core::oauth_account_label(&method).is_some() && supports(key) {
            route.api_method = Some(method);
            return;
        }
    }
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
    // The picker saves qualified model specs. Keep an explicit pin even if
    // the catalog is stale or the credential is missing: the gateway must
    // reject a missing login, never substitute a different one.
    if let Some((_, model)) = configured.split_once(':') {
        if !provider::is_listable_model_name(model)
            || crate::serverless_runtime::is_internal_codex_model(model)
        {
            return None;
        }
        return match super::exact_route::Selection::new(String::new()).select_spec(configured) {
            Ok(mut selection) => {
                selection.bind_implicit_subscription(keys);
                Some(selection)
            }
            Err(_) => {
                crate::logging::debug("Ignoring an invalid qualified default model");
                None
            }
        };
    }
    keys.iter().find_map(|key| {
        let (provider, family) = match key.split(':').next() {
            Some("claude" | "anthropic-api") => ("anthropic", "claude"),
            Some("openai" | "openai-api") => ("openai", "openai"),
            _ => return None,
        };
        // A bare model never authorizes replacing a subscription login
        // with a metered key, even when only the API catalog lists it.
        if matches!(key.as_str(), "openai-api" | "anthropic-api")
            && keys.iter().any(|k| k.split(':').next() == Some(family))
        {
            return None;
        }
        let method = ServerlessGatewayProvider::pool_key_to_api_method(key);
        if key.contains(':') && jcode_provider_core::oauth_account_label(&method).is_none() {
            return None;
        }
        if !super::exact_route::compatible(provider, Some(&method), configured)
            || crate::serverless_runtime::is_internal_codex_model(configured)
            || !provider::is_listable_model_name(configured)
        {
            return None;
        }
        if jcode_provider_core::core_provider_for_model(configured) != Some(family)
            && !catalog(std::slice::from_ref(key))
                .iter()
                .any(|r| r.model == configured && r.available)
        {
            return None;
        }
        Some(super::exact_route::Selection {
            provider: provider.to_owned(),
            allow_account_failover: jcode_provider_core::oauth_account_label(&method).is_some(),
            allow_model_fallback: false,
            reasoning_effort: None,
            route: Some(jcode_serverless::gateway::TurnRoute {
                model: configured.to_owned(),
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
    let available = routes.iter().filter(|route| route.available);
    let route = available
        .clone()
        .find(|route| route.model == preferred)
        .or_else(|| {
            let ids: Vec<_> = available
                .clone()
                .map(|route| route.model.as_str())
                .collect();
            let best = crate::auth::lifecycle::ranked_flagship_for_provider(provider, &ids)?;
            available.clone().find(|route| route.model == best)
        })
        .or_else(|| available.into_iter().next());
    let Some(route) = route else {
        return selection;
    };
    super::exact_route::Selection {
        provider: provider.to_owned(),
        allow_account_failover: true,
        allow_model_fallback: true,
        reasoning_effort: None,
        route: Some(jcode_serverless::gateway::TurnRoute {
            model: route.model.clone(),
            api_method: Some(method),
        }),
    }
}

/// Bootstrap happens before catalog prefetch. Reconcile the *model* of an
/// automatic choice against this same login at submission, never the current
/// global login, another uploaded key, or the first alphabetical catalog row.
pub(super) async fn reconcile_openai_default(
    selected: &mut super::exact_route::Selection,
    first_turn: bool,
) {
    if !selected.allow_model_fallback
        || selected.provider != "openai"
        || super::mobile_relay::read_only()
    {
        return;
    }
    let Some(scope) = selected.account_label() else {
        return;
    };
    let Some(route) = selected.route.as_mut() else {
        return;
    };
    if first_turn && provider::cached_openai_model_ids_for_scope(&scope).is_none() {
        let key = format!("openai:{scope}");
        // Discovery is best effort. Don't hold up a first message if the
        // catalog endpoint is offline. The gateway can still repair a denial.
        if ServerlessGatewayProvider::vault_provider_keys().contains(&key)
            && !matches!(
                tokio::time::timeout(std::time::Duration::from_secs(2), refresh_key(&key, false))
                    .await,
                Ok(Ok(()))
            )
        {
            crate::logging::debug(
                "serverless: OpenAI default discovery unavailable before first turn",
            );
        }
    }
    if provider::model_availability_for_scope(&scope, &route.model).state
        == provider::AccountModelAvailabilityState::Unavailable
        && let Some(model) = provider::get_best_available_openai_model_for_scope(&scope)
        && super::exact_route::compatible("openai", route.api_method.as_deref(), &model)
        && selected.reasoning_effort.as_deref().is_none_or(|effort| {
            jcode_provider_core::inferred_reasoning_efforts(Some("openai"), Some(&model))
                .contains(&effort)
        })
    {
        route.model = model;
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
                crate::auth::codex::load_api_key_credentials()?.access_token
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

pub(super) fn models_for_key(key: &str) -> Vec<String> {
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
            if let Ok(key) = crate::auth::codex::load_api_key_credentials()
                && let Some(models) = provider::cached_openai_model_ids_for_scope(
                    &provider::openai_catalog_scope_for_credential(false, &key.access_token),
                )
            {
                return models;
            }
            provider::ALL_OPENAI_MODELS
                .iter()
                .map(|m| (*m).to_owned())
                .collect()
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
        .filter(|route| !crate::serverless_runtime::is_internal_codex_model(&route.model))
        .filter(|route| {
            let provider = if route.api_method.starts_with("openai-") {
                "openai"
            } else {
                "anthropic"
            };
            super::exact_route::compatible(provider, Some(&route.api_method), &route.model)
        })
        .filter(|route| seen.insert((route.model.clone(), route.api_method.clone())))
        .collect()
}

include!("routing_catalog_part_01.rs");
