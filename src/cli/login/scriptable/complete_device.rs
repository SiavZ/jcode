// Purpose: Finish the Muse and Copilot device logins.
// Invariants: A cancelled or replaced flow never saves credentials.
// Outbound module/file tree:
// src/cli/login/scriptable/complete_device.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/login/copilot_host.rs
// ├── src/cli/login/device_login.rs
// └── src/cli/login/scriptable.rs
use super::*;

pub(in crate::cli::login) async fn complete_scriptable_muse_subscription_login(
    provider_id: &str,
    options: &LoginOptions,
) -> Result<LoginFlowOutcome> {
    auth::muse::ensure_enabled()?;
    let pending_path = pending_login_path("muse-subscription", options.flow_id.as_deref())?;
    let PendingScriptableLogin::MuseSubscription {
        device_code,
        interval,
        ..
    } = load_pending_login(&pending_path, "muse-subscription")?
    else {
        anyhow::bail!("Pending Muse subscription login state is invalid.");
    };

    let client = crate::auth::muse::http_client()?;
    let credentials = super::super::device_login::poll_muse_subscription_until_decided_by_code(
        &client,
        &device_code,
        interval,
    )
    .await?;

    let _lock = lock_pending_login(&pending_path)?;
    confirm_live_muse_subscription_flow(&pending_path, &device_code)?;
    auth::muse::save_credentials(&credentials)?;
    clear_pending_login(&pending_path);
    drop(_lock);

    crate::telemetry::record_auth_success(provider_id, "oauth_device_code");
    emit_scriptable_auth_success(
        options.json,
        ScriptableAuthSuccess {
            status: "authenticated",
            provider: provider_id.to_string(),
            account_label: None,
            credentials_path: Some(auth::muse::credentials_path()?.display().to_string()),
            email: None,
        },
    )?;
    if !options.json {
        eprintln!("Muse subscription login complete.");
        eprintln!("Saved at {}", auth::muse::credentials_path()?.display());
    }
    Ok(LoginFlowOutcome::Completed)
}

pub(in crate::cli::login) async fn complete_scriptable_copilot_login(
    provider_id: &str,
    options: &LoginOptions,
) -> Result<LoginFlowOutcome> {
    let pending_path = pending_login_path("copilot", options.flow_id.as_deref())?;
    let (pending, pending_before) = super::super::copilot_host::pending_snapshot(&pending_path)?;
    let PendingScriptableLogin::Copilot {
        login,
        device_code,
        interval,
        verification_uri,
        ..
    } = pending
    else {
        anyhow::bail!("Pending Copilot login state is invalid.");
    };

    let login = match login {
        Some(login) => login,
        None => {
            // Flows saved before host capture were always started for github.com.
            anyhow::ensure!(
                !auth::copilot::CopilotEndpoints::load()?.is_enterprise(),
                "Legacy pending Copilot login belongs to github.com; start a new login after changing hosts"
            );
            auth::copilot::CopilotLogin::begin(Some("github.com"))?
        }
    };
    let endpoints = login.endpoints()?;
    let verification_url = reqwest::Url::parse(&verification_uri)
        .context("Invalid pending Copilot verification URL")?;
    anyhow::ensure!(
        verification_url.host_str() == Some(endpoints.host.as_str()),
        "Copilot login host changed. Start a new login with --print-auth-url."
    );
    if let Some(host) = options.copilot_enterprise_url.as_deref() {
        anyhow::ensure!(
            auth::copilot::CopilotEndpoints::from_enterprise_url(Some(host.trim()))? == endpoints,
            "--enterprise-url must match the pending Copilot login host"
        );
    }
    let client = crate::provider::shared_http_client();
    let token = tokio::time::timeout(
        std::time::Duration::from_secs(30 * 60),
        auth::copilot::poll_for_access_token_with_endpoints(
            &client,
            &device_code,
            interval,
            &endpoints,
        ),
    )
    .await
    .map_err(|_| anyhow::anyhow!("Copilot login timed out; start a new login"))??;
    if !options.no_validate {
        auth::copilot::exchange_github_token_with_endpoints(&client, &token, &endpoints).await?;
    }
    let username = auth::copilot::fetch_github_username_with_endpoints(&client, &token, &endpoints)
        .await
        .unwrap_or_else(|_| "unknown".to_string());
    super::super::copilot_host::commit_pending(
        &pending_path,
        &pending_before,
        &login,
        &token,
        &username,
    )?;
    crate::telemetry::record_auth_success(provider_id, "oauth_device_code");
    emit_scriptable_auth_success(
        options.json,
        ScriptableAuthSuccess {
            status: "authenticated",
            provider: provider_id.to_string(),
            account_label: Some(username.clone()),
            credentials_path: Some(auth::copilot::saved_hosts_path().display().to_string()),
            email: None,
        },
    )?;
    if !options.json {
        eprintln!("✓ Authenticated as {} via GitHub Copilot", username);
        eprintln!("Saved at {}", auth::copilot::saved_hosts_path().display());
    }
    Ok(LoginFlowOutcome::Completed)
}
