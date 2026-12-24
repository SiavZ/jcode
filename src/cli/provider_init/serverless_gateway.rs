// Purpose: Build the gateway provider when the process runs with a serverless grant.
// Invariants: A missing grant is an error, never permission to use a local provider.
// Outbound module/file tree:
// src/cli/provider_init/serverless_gateway.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/provider_init.rs
use anyhow::{Context, Result};
use std::sync::Arc;

use super::{ProviderChoice, init_provider_with_model_policy};
use crate::provider;

/// Check runtime intent before any local provider or saved route is consulted.
/// A missing grant is a failed cloud bootstrap, never permission to run locally.
pub(super) async fn gateway_provider_if_requested(
    choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<Option<Arc<dyn provider::Provider>>> {
    let grant = match jcode_env::var(crate::serverless_client::SERVERLESS_GRANT_ENV) {
        Ok(grant) => Some(grant),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            anyhow::bail!("Serverless grant is not valid Unicode")
        }
    };
    let requested = jcode_env::var(crate::serverless_client::SERVERLESS_RUNTIME_ENV)
        .map(|runtime| runtime.trim().eq_ignore_ascii_case("serverless"))
        .unwrap_or(false)
        || grant
            .as_deref()
            .is_some_and(|grant| !grant.trim().is_empty());
    if !requested {
        return Ok(None);
    }
    anyhow::ensure!(
        grant
            .as_deref()
            .is_some_and(|grant| !grant.trim().is_empty()),
        "Serverless runtime requires a gateway grant, refusing local provider initialization"
    );
    if jcode_env::var(crate::serverless_client::SERVERLESS_PROVIDER_ENV)
        .is_ok_and(|provider| provider.trim().eq_ignore_ascii_case("worker"))
    {
        // Enter below gateway dispatch, leaving the grant and runtime intact.
        // The local provider owns model selection, but never the agent loop.
        let local = init_provider_with_model_policy(
            choice,
            model,
            false,
            false,
            false,
            true,
            &Default::default(),
        )
        .await
        .context("Failed to initialize local inference for the serverless worker")?;
        return Ok(Some(Arc::new(
            crate::serverless_client::ServerlessGatewayProvider::from_env_with_inference(local)?,
        )));
    }
    let gateway: Arc<dyn provider::Provider> =
        Arc::new(crate::serverless_client::ServerlessGatewayProvider::from_env()?);
    // Even a flag naming the current default changes its intent to a pin.
    if let Some(model) = model.filter(|model| !model.trim().is_empty()) {
        gateway.set_model(model).with_context(|| format!(
                "Serverless gateway could not select requested model/account route '{model}'. The saved pins were not replaced and no local provider was initialized."
            ))?;
    }
    Ok(Some(gateway))
}
