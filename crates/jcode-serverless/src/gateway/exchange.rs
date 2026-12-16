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
    let Ok(tenant_id) = verifier(req.account_token.clone()).await else {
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
    if let Err(error) = validate_byok_snapshot(&req.credentials) {
        return respond(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            error.to_string().as_bytes(),
        )
        .await;
    }
    const GRANT_TTL_SECS: u64 = 3600;
    let grant = signer.issue(&tenant_id, &req.provider, GRANT_TTL_SECS);
    let mut imported_providers = 0usize;
    let mut stored_providers: Vec<String> = Vec::new();
    let proxy_addr = proxy_endpoint
        .strip_prefix("http://")
        .unwrap_or(proxy_endpoint.as_str());
    if !req.oauth_credentials.is_empty() && req.routing.is_none() {
        return respond(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            b"OAuth metadata requires exact account routing",
        )
        .await;
    }
    if !req.credentials.is_empty() || req.routing.is_some() {
        let Ok(mut proxy_sock) = TcpStream::connect(proxy_addr).await else {
            return respond(
                &mut stream,
                "502 Bad Gateway",
                "text/plain",
                b"auth proxy unreachable",
            )
            .await;
        };
        let cred_json = req.vault_import_payload()?;
        let http_req = format!(
            "POST /v1/vault/import HTTP/1.1\r\nHost: {proxy_addr}\r\n{}: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            GRANT_HEADER,
            grant.expose(),
            cred_json.len(),
            cred_json
        );
        proxy_sock.write_all(http_req.as_bytes()).await?;
        proxy_sock.flush().await?;
        let mut raw = String::new();
        proxy_sock.read_to_string(&mut raw).await?;
        if !raw.starts_with("HTTP/1.1 200") {
            if let TenantId::Remote(ref id) = tenant_id {
                onboarding::record_event(
                    &storage_root.join("tenants").join(id),
                    "vault_import_failed",
                    None,
                    &format!("{} · {}", req.provider, raw.lines().next().unwrap_or("")),
                );
            }
            return respond(
                &mut stream,
                "502 Bad Gateway",
                "text/plain",
                b"vault import failed",
            )
            .await;
        }
        if let Some((_, body_str)) = raw.split_once("\r\n\r\n")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(body_str)
            && let Some(arr) = v["providers"].as_array()
        {
            stored_providers = arr
                .iter()
                .filter_map(|p| p.as_str().map(String::from))
                .collect();
        }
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
    if let Some(ref email) = req.account_email
        && let TenantId::Remote(ref id) = tenant_id
    {
        let dir = storage_root.join("tenants").join(id);
        let meta = serde_json::json!({ "email": email });
        if let Err(err) = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join("account.json"), meta.to_string()))
        {
            crate::gateway::oplog::log(format!(
                "gateway could not persist account metadata: {err}"
            ));
        }
    }
    if let TenantId::Remote(ref id) = tenant_id {
        onboarding::record_event(
            &storage_root.join("tenants").join(id),
            "grant",
            None,
            &format!(
                "login · {} · uploaded {} · vault has [{}]",
                req.provider,
                imported_providers,
                stored_providers.join(", ")
            ),
        );
    }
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
