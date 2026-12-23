// Purpose: Exchange validated snapshots and serialize renewable grants by provider.
// Invariants: Verify the original tenant and provider and send refresh metadata only for matching OAuth tokens.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/mobile_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/preflight.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_capability.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_manifest.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_01.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: serverless gateway [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/bootstrap.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/vault_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/serverless_client/interactive.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_capability.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_manifest.rs
// └── crates/jcode-app-core/src/serverless_client_tests.rs
//! Local-client grant renewal. Clones share one lock per provider and never re-upload
//! stale credential snapshots or mutate process-global serverless state.
use super::*;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Exchange a Jcode account token (+ optional BYOK credentials) for a signed
/// `X-Jcode-Tenant-Grant` from `POST /v1/auth/exchange`.
pub async fn exchange_grant(
    gateway_url: &str,
    account_token: &str,
    provider: &str,
    credentials: HashMap<String, String>,
) -> Result<GrantExchange> {
    exchange_grant_with_routing(gateway_url, account_token, provider, credentials, None).await
}

/// Exchange credentials together with a local routing policy snapshot.
pub async fn exchange_grant_with_routing(
    gateway_url: &str,
    account_token: &str,
    provider: &str,
    credentials: HashMap<String, String>,
    routing: Option<jcode_provider_core::VaultRoutingManifest>,
) -> Result<GrantExchange> {
    jcode_serverless::gateway::validate_byok_snapshot(&credentials)?;
    let client = build_http_client(gateway_url)?;
    let read_only = credentials.is_empty() && routing.is_none();
    if routing.is_some() {
        routing_capability::require_routing_capability(&client, gateway_url).await?;
    }
    let url = format!("{}/v1/auth/exchange", gateway_url.trim_end_matches('/'));
    let mut body = serde_json::json!({
        "account_token": account_token,
        "provider": provider,
        "credentials": credentials,
    });
    // Cosmetic operator metadata, never an authentication or routing input.
    if let Some(email) = crate::provider_catalog::load_env_value_from_env_or_config(
        crate::subscription_catalog::JCODE_ACCOUNT_EMAIL_ENV,
        crate::subscription_catalog::JCODE_ENV_FILE,
    )
    .filter(|email| !email.trim().is_empty())
    {
        body["account_email"] = serde_json::Value::String(email.trim().to_owned());
    }
    if let Some(routing) = routing {
        let oauth_credentials = collect_oauth_credentials(&credentials, &routing);
        if !oauth_credentials.is_empty() {
            body["oauth_credentials"] = serde_json::to_value(oauth_credentials)?;
        }
        body["routing"] = serde_json::to_value(routing)?;
    }
    let mut request = client.post(&url).json(&body);
    if read_only {
        // Don't spend the full vault upload deadline on one renewal probe.
        request = request.timeout(Duration::from_secs(15));
    }
    let resp = request
        .send()
        .await
        .with_context(|| format!("could not reach serverless gateway at {url}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        if read_only && crate::network_retry::transient_gateway_status(status.as_u16()) {
            // Preserve a typed status, not an untrusted proxy error page.
            resp.error_for_status_ref()
                .context("Serverless grant service unavailable")?;
        }
        let body = resp
            .text()
            .await
            .unwrap_or_else(|error| format!("<could not read error response: {error}>"));
        anyhow::bail!("auth exchange failed ({status}): {}", body.trim());
    }
    resp.json::<GrantExchange>()
        .await
        .context("invalid JSON from /v1/auth/exchange")
}

/// Upload this machine's current signed-in accounts as the tenant's vault
/// snapshot, the same exchange `jcode --serverless` performs at launch.
pub(super) async fn reupload_local_vault(
    gateway_url: &str,
    provider: &str,
    repair: Option<(&jcode_serverless::gateway::TurnContext, &str)>,
) -> Result<()> {
    anyhow::ensure!(
        !mobile_relay::read_only(),
        "The mobile relay cannot replace hosted logins. Sync logins from your computer."
    );
    let account_token = crate::subscription_catalog::configured_api_key()
        .context("Local account sign-in required to re-upload credentials")?;
    if let Some((_, grant)) = repair {
        // Do not replace another tenant's credentials if the user switched
        // Jcode logins after starting this session. Verify without importing,
        // then use the very same account token for the actual exchange.
        let (tenant, _) = grant.split_once(':').context("Invalid serverless grant")?;
        let check = exchange_grant(gateway_url, &account_token, provider, HashMap::new()).await?;
        anyhow::ensure!(
            check.provider == provider && !tenant.is_empty() && tenant == check.tenant_id,
            "Serverless account changed. Reconnect before syncing logins."
        );
    }
    refresh_local_oauth_accounts().await;
    let (creds, vault_keys, api_slots) = collect_local_byok_upload();
    anyhow::ensure!(!creds.is_empty(), "{NO_LOCAL_PROVIDER_ACCOUNT}");
    let routing = routing_manifest::collect(&creds, &vault_keys, &api_slots);
    if let Some((context, _)) = repair {
        let present = match context.route.as_ref() {
            Some(route) => {
                crate::serverless_runtime::snapshot_contains_route(provider, route, &routing)
            }
            None => creds.contains_key(provider),
        };
        anyhow::ensure!(
            present,
            "{MISSING_VAULT_ACCOUNT} Your message was received, but that login is unavailable locally. Use /login or choose another account with /model before sending again."
        );
    }
    exchange_grant_with_routing(gateway_url, &account_token, provider, creds, Some(routing))
        .await?;
    Ok(())
}

type ProviderGrants = HashMap<String, Arc<Mutex<CurrentGrant>>>;

#[derive(Clone)]
pub(super) struct GrantLifecycle {
    gateway_url: String,
    tenant_id: String,
    grants: Arc<std::sync::Mutex<ProviderGrants>>,
}

#[derive(Default)]
struct CurrentGrant {
    token: String,
    expires_at: u64,
    retry_after: u64,
    renewal_failed_offline: bool,
}

impl CurrentGrant {
    fn fallback(&self) -> Result<String> {
        if self.expires_at > now_unix_s() {
            return Ok(self.token.clone());
        }
        if self.renewal_failed_offline {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Serverless grant renewal unavailable: connection error",
            )
            .into());
        }
        anyhow::bail!("Serverless grant renewal unavailable")
    }
}

// Check the cache key, not the signature. Only the gateway can verify the latter.
fn expiry(token: &str, tenant: &str, provider: &str) -> Option<u64> {
    let (payload, _) = token.rsplit_once('.')?;
    let (owner, rest) = payload.split_once(':')?;
    let (scope, timestamp) = rest.split_once(':')?;
    if owner != tenant || scope != provider {
        return None;
    }
    match timestamp.parse() {
        Ok(expires_at) => Some(expires_at),
        Err(_) => {
            crate::logging::debug("Invalid serverless grant expiry timestamp");
            None
        }
    }
}

impl GrantLifecycle {
    pub(super) fn new(
        gateway_url: String,
        initial_grant: String,
        provider: String,
        tenant_id: String,
    ) -> Self {
        let initial = CurrentGrant {
            expires_at: expiry(&initial_grant, &tenant_id, &provider).unwrap_or(0),
            token: initial_grant,
            ..Default::default()
        };
        Self {
            gateway_url,
            tenant_id,
            grants: Arc::new(std::sync::Mutex::new(HashMap::from([(
                provider,
                Arc::new(Mutex::new(initial)),
            )]))),
        }
    }

    // A model switch needs a read-only exchange, never another provider's
    // still-valid token. Drop the map lock before awaiting network I/O.
    fn current(&self, provider: &str) -> Arc<Mutex<CurrentGrant>> {
        self.grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(provider.to_owned())
            .or_default()
            .clone()
    }

    pub(super) async fn grant(&self, provider: &str) -> Result<String> {
        self.grant_with(provider, || async {
            anyhow::ensure!(
                !mobile_relay::execution(),
                "Reconnect to renew mobile access"
            );
            let account_token = crate::subscription_catalog::configured_api_key()
                .context("Local account sign-in required to renew serverless grant")?;
            // Empty credentials are intentional: renewal must not overwrite the
            // proxy's newer rotated OAuth credentials or selected routing policy.
            exchange_grant(&self.gateway_url, &account_token, provider, HashMap::new()).await
        })
        .await
    }

    async fn grant_with<F, Fut>(&self, provider: &str, renew: F) -> Result<String>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<GrantExchange>>,
    {
        let state = self.current(provider);
        let mut current = state.lock().await;
        let now = now_unix_s();
        if current.expires_at > now.saturating_add(60) {
            return Ok(current.token.clone());
        }
        if current.retry_after > now {
            return current.fallback();
        }
        // Retry only connection failures, before any turn is submitted. A
        // network wake-up can outlast a single DNS lookup. Keep the lock so
        // concurrent callers share the recovery attempt.
        let mut result = renew().await;
        let mut changes = crate::network_retry::NetworkChanges::new();
        for delay in [1, 2, 4] {
            if current.expires_at > now_unix_s()
                || !matches!(&result, Err(e) if e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect() && !e.is_timeout()))
            {
                break;
            }
            changes.wait(Duration::from_secs(delay)).await;
            result = renew().await;
        }
        let refreshed = match result {
            Ok(value) => value,
            Err(error) => {
                // Keep only the transport classification during cooldown. Exchange
                // context and HTTP error bodies can include URLs or credentials.
                current.renewal_failed_offline = error
                    .downcast_ref::<reqwest::Error>()
                    .is_some_and(preflight::transient_http);
                // Do not suppress the next turn retry (3s) after expiry.
                let now = now_unix_s();
                current.retry_after = if current.expires_at > now {
                    current.expires_at.min(now.saturating_add(10))
                } else {
                    now.saturating_add(2)
                };
                return current.fallback();
            }
        };
        // Never silently attach an existing session to a different local login.
        anyhow::ensure!(
            refreshed.tenant_id == self.tenant_id && refreshed.provider == provider,
            "Serverless grant renewal identity changed"
        );
        let expires_at = expiry(&refreshed.grant, &self.tenant_id, provider)
            .context("Malformed renewed serverless grant")?;
        anyhow::ensure!(
            expires_at > now_unix_s().saturating_add(60),
            "Renewed serverless grant expires too soon"
        );
        current.token = refreshed.grant;
        current.expires_at = expires_at;
        current.retry_after = 0;
        current.renewal_failed_offline = false;
        Ok(current.token.clone())
    }
}

/// Collect refresh metadata only for explicit OAuth routes whose access token
/// exactly matches the snapshot being uploaded. This runs on the user's local
/// client, never in a tenant runtime. API-key routes and stale snapshots cannot
/// accidentally acquire a different account's refresh credentials.
pub(super) fn collect_oauth_credentials(
    credentials: &HashMap<String, String>,
    routing: &jcode_provider_core::VaultRoutingManifest,
) -> HashMap<String, serde_json::Value> {
    fn optional_metadata<T>(result: anyhow::Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(_) => {
                crate::logging::debug("Serverless OAuth refresh metadata unavailable");
                None
            }
        }
    }
    collect_oauth_with(credentials, routing, |kind, label| match kind {
        "claude" => optional_metadata(crate::auth::claude::load_credentials_for_account(label))
            .map(|c| (c.access_token, c.refresh_token, c.expires_at, None, None)),
        "openai" => {
            optional_metadata(crate::auth::codex::load_credentials_for_account(label)).map(|c| {
                (
                    c.access_token,
                    c.refresh_token,
                    c.expires_at.unwrap_or(0),
                    c.account_id,
                    c.id_token,
                )
            })
        }
        _ => None,
    })
}

fn collect_oauth_with(
    credentials: &HashMap<String, String>,
    routing: &jcode_provider_core::VaultRoutingManifest,
    mut load: impl FnMut(&str, &str) -> Option<(String, String, i64, Option<String>, Option<String>)>,
) -> HashMap<String, serde_json::Value> {
    let mut metadata = HashMap::new();
    for route in &routing.routes {
        let Some(uploaded) = credentials.get(&route.slot) else {
            continue;
        };
        let Some((kind, label)) = route.account_key.split_once(':') else {
            continue;
        };
        if !matches!(
            (kind, route.provider.as_str()),
            ("claude", "anthropic") | ("openai", "openai")
        ) {
            continue;
        }
        let Some((access_token, refresh_token, expires_at, account_id, id_token)) =
            load(kind, label)
        else {
            continue;
        };
        if access_token == *uploaded && !refresh_token.trim().is_empty() {
            metadata.insert(
                route.slot.clone(),
                serde_json::json!({
                    "provider": route.provider,
                    "refresh_token": refresh_token,
                    "expires_at_unix_ms": u64::try_from(expires_at).unwrap_or(0),
                    "account_id": account_id,
                    "id_token": id_token,
                }),
            );
        }
    }
    metadata
}

#[cfg(test)]
mod tests;
