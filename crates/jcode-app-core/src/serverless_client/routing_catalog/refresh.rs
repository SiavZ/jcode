// Purpose: Refresh credential-scoped Anthropic and OpenAI model catalogs.
// Invariants: Bypass fresh caches on demand and persist only successful nonempty catalog results.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/routing_catalog/refresh.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/routing_catalog/refresh.rs
// ├── crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog.rs
// └── crates/jcode-app-core/src/serverless_client/routing_catalog_part_01.rs
use crate::provider;

/// Refresh the same local credential-scoped catalogs used by the native
/// providers. Discovery does not mutate the session's remote account/model pin.
pub(in crate::serverless_client) async fn refresh(
    keys: &[String],
    force: bool,
) -> anyhow::Result<()> {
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

pub(super) async fn refresh_key(key: &str, force: bool) -> anyhow::Result<()> {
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
