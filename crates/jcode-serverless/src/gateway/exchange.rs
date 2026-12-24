//! Purpose: Verify account tokens and exchange credential snapshots for tenant grants.
//! Invariants: A nonempty vault snapshot requires a supported primary slot. OAuth metadata requires exact account routing.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway/exchange.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/onboarding.rs
//! ├── crates/jcode-serverless/src/gateway/oplog.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless/src/gateway/exchange.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/request.rs
//! └── crates/jcode-serverless/src/gateway/tests.rs
use super::*;

/// Empty exchanges can reuse a stored vault or bootstrap sign-in. A nonempty
/// snapshot replaces the vault, so it must contain a runnable primary slot.
/// Reject before issuing a grant so interactive clients can boot locally.
pub fn validate_byok_snapshot(credentials: &HashMap<String, String>) -> Result<()> {
    anyhow::ensure!(
        credentials.is_empty()
            || ["anthropic", "openai"].iter().any(|slot| {
                credentials
                    .get(*slot)
                    .is_some_and(|key| !key.trim().is_empty())
            }),
        "This vault has no Claude or OpenAI account. Update Jcode for worker-backed inference or run `jcode --no-serverless`."
    );
    Ok(())
}

impl AuthExchangeRequest {
    pub(super) fn vault_import_payload(&self) -> Result<String> {
        match &self.routing {
            Some(routing) => Ok(serde_json::to_string(&serde_json::json!({
                "credentials": self.credentials,
                "routing": routing,
                "oauth_credentials": self.oauth_credentials,
            }))?),
            None => {
                anyhow::ensure!(
                    self.oauth_credentials.is_empty(),
                    "OAuth metadata requires exact account routing"
                );
                Ok(serde_json::to_string(&self.credentials)?)
            }
        }
    }
}

pub(super) async fn handle(
    mut stream: TcpStream,
    storage_root: PathBuf,
    proxy_endpoint: String,
    signer: TenantGrantSigner,
    handlers: GatewayHandlers,
    metrics: Arc<StdMutex<GatewayMetrics>>,
    body: Vec<u8>,
) -> Result<()> {
    let Some(verifier) = handlers.account_verifier else {
        return respond(
            &mut stream,
            "501 Not Implemented",
            "text/plain",
            b"account verifier not configured",
        )
        .await;
    };
    let Ok(req) = serde_json::from_slice::<AuthExchangeRequest>(&body) else {
        return respond(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            b"invalid exchange json",
        )
        .await;
    };
    let Ok(tenant_id @ TenantId::Remote(_)) = verifier(req.account_token.clone()).await else {
        metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .auth_rejections += 1;
        return respond(
            &mut stream,
            "401 Unauthorized",
            "text/plain",
            b"invalid account token",
        )
        .await;
    };
    // A grant exchange is not an explicit logout. Older relays can submit
    // an empty manifest at startup. Forwarding that to AuthProxy would
    // revoke every credential, including those in use by other sessions.
    // Credential-free renewals and worker grants omit routing entirely.
    if req.routing.is_some() && req.credentials.is_empty() {
        return respond(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            b"Cannot replace the vault with an empty account snapshot during sign-in.",
        )
        .await;
    }
    if let Err(error) = validate_byok_snapshot(&req.credentials) {
        return respond(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            error.to_string().as_bytes(),
        )
        .await;
    }
    if crate::auth_proxy::validate_upload(
        &req.credentials,
        req.routing.as_ref(),
        &req.oauth_credentials,
    )
    .is_err()
    {
        return respond(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            b"Invalid account routing or credential metadata. Sync your logins again. No credentials changed.",
        )
        .await;
    }
    let store = crate::TenantStore::for_tenant(&storage_root, tenant_id.clone())?;
    const GRANT_TTL_SECS: u64 = 3600;
    let grant = signer.issue(&tenant_id, &req.provider, GRANT_TTL_SECS);
    let mut imported_providers = 0usize;
    let mut stored_providers: Vec<String> = Vec::new();
    let proxy_addr = proxy_endpoint
        .strip_prefix("http://")
        .unwrap_or(proxy_endpoint.as_str());
    if !req.credentials.is_empty() || req.routing.is_some() {
        // An exchange replaces the entire vault, even when the caller
        // only has one login. Hold the gate through AuthProxy's reply.
        let import = match vault_routes::begin_import(&store, &req).await {
            Ok(Some(guard)) => guard,
            Ok(None) => return respond(
                &mut stream,
                "409 Conflict",
                "text/plain",
                b"Sign-in would remove an account in use by a hosted turn. Sync all active logins or wait for the turn to finish. No credentials changed.",
            ).await,
            Err(_) => return respond(
                &mut stream,
                "503 Service Unavailable",
                "text/plain",
                b"Could not verify active hosted accounts. No credentials changed.",
            ).await,
        };
        let published = vault_exchange::publish(proxy_addr, &grant, &req, import).await;
        stored_providers = match published {
            Ok(providers) => providers,
            Err(error) => {
                let message = error.message();
                let detail = message.clone();
                onboarding::off_worker(&store, move |store| {
                    onboarding::record_event(store, "vault_import_failed", None, &detail);
                })
                .await;
                return respond(
                    &mut stream,
                    error.status(),
                    "text/plain",
                    message.as_bytes(),
                )
                .await;
            }
        };
        imported_providers = req.credentials.len();
    } else if let Ok(mut proxy_sock) = TcpStream::connect(proxy_addr).await {
        let http_req = format!(
            "GET /v1/vault/providers HTTP/1.1\r\nHost: {proxy_addr}\r\n{}: {}\r\nConnection: close\r\n\r\n",
            GRANT_HEADER,
            grant.expose()
        );
        if proxy_sock.write_all(http_req.as_bytes()).await.is_ok()
            && proxy_sock.flush().await.is_ok()
        {
            let mut raw = String::new();
            if proxy_sock.read_to_string(&mut raw).await.is_ok()
                && raw.starts_with("HTTP/1.1 200")
                && let Some((_, body_str)) = raw.split_once("\r\n\r\n")
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(body_str)
                && let Some(arr) = v["providers"].as_array()
            {
                stored_providers = arr
                    .iter()
                    .filter_map(|p| p.as_str().map(String::from))
                    .collect();
            }
        }
    }
    metrics
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tenants_seen
        .insert(tenant_id.as_key().to_string());
    // Persist cosmetic account metadata (email) so the operator dashboard can
    // display it instead of the opaque tenant ID key.
    if let Some(ref email) = req.account_email {
        let meta = serde_json::json!({ "email": email });
        if let Err(err) = store.replace_scoped("account.json", meta.to_string().as_bytes()) {
            crate::gateway::oplog::log(format!(
                "gateway could not persist account metadata: {err}"
            ));
        }
    }
    let detail = format!(
        "login · {} · uploaded {} · vault has [{}]",
        req.provider,
        imported_providers,
        stored_providers.join(", ")
    );
    onboarding::off_worker(&store, move |store| {
        onboarding::record_event(store, "grant", None, &detail);
    })
    .await;
    let out = serde_json::json!({
        "tenant_id": tenant_id.as_key(),
        "provider": req.provider,
        "grant": grant.expose(),
        "expires_in": GRANT_TTL_SECS,
        "imported_providers": imported_providers,
        "stored_providers": stored_providers,
    })
    .to_string();
    respond(&mut stream, "200 OK", "application/json", out.as_bytes()).await
}
