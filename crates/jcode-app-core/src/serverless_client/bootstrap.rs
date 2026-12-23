// Purpose: Prepare a tenant grant for TUI startup and claim eligible feedback invitations.
// Invariants: Require gateway capabilities before credential upload and never replace the vault with an empty routed snapshot.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/bootstrap.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/serverless_client/mobile_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_capability.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_manifest.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_01.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/bootstrap.rs
// ├── crates/jcode-app-core/examples/serverless_deploy_probe.rs
// ├── crates/jcode-app-core/examples/serverless_parity_acceptance.rs
// └── crates/jcode-app-core/src/serverless_client.rs
use super::*;

/// Exchange the user's Jcode account token + local BYOK auths and populate the
/// process environment so the full Jcode TUI launches directly against the
/// serverless runtime.
pub async fn bootstrap_serverless_tui_env(
    gateway_url: &str,
    provider_arg: &str,
) -> Result<GrantExchange> {
    crate::env::remove_var(mobile_relay::READ_ONLY);
    let account_token = crate::subscription_catalog::configured_api_key().ok_or_else(|| {
        anyhow::anyhow!(
            "No Jcode account token found. Sign in with `jcode login jcode` (or set JCODE_API_KEY) first."
        )
    })?;
    refresh_local_oauth_accounts().await;
    let (creds, vault_keys, api_slots) = collect_local_byok_upload();
    let norm = provider_arg.trim().to_ascii_lowercase();
    let provider = inference::bootstrap_provider(&norm, &creds);
    // Worker-backed inference never uploads credentials, even on renewal.
    if provider == "worker" {
        conversation::require_context_support(gateway_url, None, true).await?;
        let ex = exchange_grant(gateway_url, &account_token, provider, HashMap::new()).await?;
        install_grant(gateway_url, &ex, &[]);
        return Ok(ex);
    }
    // An empty *routed* snapshot is a logout in AuthProxy. A launch without
    // credentials must not revoke other sessions' logins for this tenant.
    anyhow::ensure!(!creds.is_empty(), "{NO_LOCAL_PROVIDER_ACCOUNT}");
    jcode_serverless::gateway::validate_byok_snapshot(&creds)?;
    let routing = routing_manifest::collect(&creds, &vault_keys, &api_slots);
    let fingerprint =
        routing_manifest::fingerprint(gateway_url, &account_token, provider, &creds, &routing)?;
    let ex = match load_cached_grant(&fingerprint, now_unix_s()) {
        Some(ex) => {
            // A downgrade or load-balanced legacy gateway must not revive an
            // otherwise fresh grant with unsafe account-routing semantics.
            routing_capability::require_routing_capability(
                &build_http_client(gateway_url)?,
                gateway_url,
            )
            .await?;
            ex
        }
        None => {
            let ex = exchange_grant_with_routing(
                gateway_url,
                &account_token,
                provider,
                creds,
                Some(routing),
            )
            .await?;
            store_cached_grant(&fingerprint, &ex, now_unix_s());
            ex
        }
    };
    install_grant(gateway_url, &ex, &vault_keys);
    Ok(ex)
}

pub async fn claim_feedback_invitation(session: &str) -> Result<bool> {
    anyhow::ensure!(
        crate::telemetry::is_enabled() && jcode_serverless::gateway::valid_session_id(session),
        "Invalid feedback request"
    );
    let url = optional_serverless_env(SERVERLESS_URL_ENV).context("Missing gateway URL")?;
    let provider = jcode_env::var(SERVERLESS_PROVIDER_ENV)?;
    let lifecycle = credential_lifecycle::GrantLifecycle::new(
        url.clone(),
        jcode_env::var(SERVERLESS_GRANT_ENV)?,
        provider.clone(),
        jcode_env::var(SERVERLESS_TENANT_ENV)?,
    );
    let request = build_client(&url, None)?
        .post(format!(
            "{}/v1/feedback/invite/{session}",
            url.trim_end_matches('/')
        ))
        .timeout(Duration::from_secs(10))
        .header(GRANT_HEADER, lifecycle.grant(&provider).await?);
    Ok(request.send().await?.error_for_status()?.json().await?)
}
