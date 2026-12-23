// Purpose: Connect a Composio account and normalize direct Google and proxy responses for the client.
// Invariants: Poll for consent before saving a connection. Check HTTP and proxy errors before returning Gmail data.
// Outbound module/file tree:
// crates/jcode-base/src/gmail/transport.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── external: Composio API [runtime]
// ├── external: Gmail API [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/gmail/transport.rs
// ├── crates/jcode-app-core/src/tool/gmail.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/operations.rs
// └── crates/jcode-base/src/gmail/tests.rs
use super::*;

impl GmailClient {
    /// Initiate a Composio Connect Link OAuth flow, open the consent screen in
    /// the user's browser, wait for them to approve, then persist the resulting
    /// connected account so future sessions are already authenticated.
    ///
    /// `open_browser` controls whether we try to launch the system browser
    /// (set false over SSH/headless; the URL is always returned).
    pub async fn connect(&self, open_browser: bool) -> Result<ComposioConnection> {
        let cfg = match &self.backend {
            GmailBackend::Composio(cfg) => cfg,
            GmailBackend::Direct => {
                anyhow::bail!(
                    "The Composio connect flow is only available when JCODE_GMAIL_BACKEND=composio."
                )
            }
        };
        let auth_config_id = cfg.auth_config_id.clone().ok_or_else(|| {
            anyhow::anyhow!(
                "No Composio Gmail auth config configured. Create a Gmail auth config in the \
                 Composio dashboard and set COMPOSIO_GMAIL_AUTH_CONFIG_ID."
            )
        })?;
        let user_id = cfg.effective_user_id();

        let link = self.create_link(cfg, &auth_config_id, &user_id).await?;
        let prompt = if !open_browser {
            "To authorize Gmail, visit:"
        } else if crate::companion_client::open_url(&link.redirect_url) {
            "Opening Gmail authorization in your browser. If it did not open, visit:"
        } else {
            "Could not launch the browser. To authorize Gmail, visit:"
        };
        eprintln!("\n{prompt}\n{}\n", link.redirect_url);

        let account = self
            .wait_for_connection(cfg, &link.connected_account_id)
            .await?;

        let email = account
            .get("data")
            .and_then(|d| d.get("email"))
            .or_else(|| account.get("email"))
            .and_then(|e| e.as_str())
            .map(|s| s.to_string());

        let connection = ComposioConnection {
            connected_account_id: link.connected_account_id,
            user_id,
            auth_config_id: Some(auth_config_id),
            email,
        };
        connection.save()?;
        Ok(connection)
    }

    /// Create a hosted Connect Link auth session.
    pub(super) async fn create_link(
        &self,
        cfg: &ComposioConfig,
        auth_config_id: &str,
        user_id: &str,
    ) -> Result<ComposioLink> {
        let endpoint = format!(
            "{}/connected_accounts/link",
            cfg.base_url.trim_end_matches('/')
        );
        let payload = json!({
            "auth_config_id": auth_config_id,
            "user_id": user_id,
        });
        let req = self
            .http
            .post(&endpoint)
            .header("x-api-key", &cfg.api_key)
            .json(&payload);
        // JSON serialization is eager, so only the request bytes need survive the await.
        drop(payload);
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(anyhow::anyhow!(
                "Composio connect-link error {}: {}",
                status,
                truncate_error(&text)
            ));
        }
        let body: Value = serde_json::from_str(&text)?;
        let redirect_url = body
            .get("redirect_url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Composio did not return a redirect_url"))?
            .to_string();
        let connected_account_id = body
            .get("connected_account_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Composio did not return a connected_account_id"))?
            .to_string();
        Ok(ComposioLink {
            connected_account_id,
            redirect_url,
        })
    }

    /// Poll a connected account until it becomes ACTIVE (or a terminal error).
    async fn wait_for_connection(
        &self,
        cfg: &ComposioConfig,
        connected_account_id: &str,
    ) -> Result<Value> {
        // INITIATED links auto-expire after ~10 minutes; poll up to ~5 minutes.
        const MAX_ATTEMPTS: u32 = 150;
        const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
        let endpoint = format!(
            "{}/connected_accounts/{}",
            cfg.base_url.trim_end_matches('/'),
            connected_account_id
        );
        for _ in 0..MAX_ATTEMPTS {
            let resp = self
                .http
                .get(&endpoint)
                .header("x-api-key", &cfg.api_key)
                .send()
                .await?;
            if resp.status().is_success() {
                let body: Value = resp.json().await?;
                let status = body
                    .get("status")
                    .or_else(|| body.get("data").and_then(|d| d.get("status")))
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                match status {
                    "ACTIVE" => return Ok(body),
                    "FAILED" | "EXPIRED" => {
                        let reason = body
                            .get("status_reason")
                            .and_then(|r| r.as_str())
                            .unwrap_or("no reason provided");
                        anyhow::bail!("Gmail connection {}: {}", status, reason);
                    }
                    _ => {}
                }
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        anyhow::bail!(
            "Timed out waiting for Gmail authorization. Re-run the connect action and finish the \
             browser consent within a few minutes."
        )
    }

    /// Send an authenticated Gmail REST request and return the parsed JSON
    /// response. Both backends produce the identical Gmail API JSON shape, so
    /// callers can deserialize into the same typed structs.
    pub(super) async fn request(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        match &self.backend {
            GmailBackend::Direct => self.request_direct(method, url, body).await,
            GmailBackend::Composio(cfg) => self.request_composio(cfg, method, url, body).await,
        }
    }

    async fn request_direct(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let token = google::get_valid_token().await?;
        let mut req = self.http.request(method, url).bearer_auth(&token);
        if let Some(ref b) = body {
            req = req.json(b);
        }
        drop(body);
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(anyhow::anyhow!(
                "Gmail API error {}: {}",
                status,
                truncate_error(&text)
            ));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&text)?)
    }

    pub(super) async fn request_composio(
        &self,
        cfg: &ComposioConfig,
        method: reqwest::Method,
        url: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let payload = build_composio_proxy_payload(cfg, method.as_str(), url, body);
        let endpoint = format!("{}/tools/execute/proxy", cfg.base_url.trim_end_matches('/'));
        let req = self
            .http
            .post(&endpoint)
            .header("x-api-key", &cfg.api_key)
            .json(&payload);
        // JSON serialization is eager, so only the request bytes need survive the await.
        drop(payload);
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(anyhow::anyhow!(
                "Composio proxy error {}: {}",
                status,
                truncate_error(&text)
            ));
        }
        let mut envelope: Value = serde_json::from_str(&text)?;
        // Composio wraps the upstream response as { data, status, headers }.
        if let Some(inner) = envelope.get("status").and_then(|s| s.as_u64())
            && inner >= 400
        {
            return Err(anyhow::anyhow!(
                "Gmail API error {} (via Composio): {}",
                inner,
                envelope
                    .get("data")
                    .map_or_else(String::new, |data| truncate_error(&data.to_string()))
            ));
        }
        if let Some(err) = envelope.get("error").filter(|e| !e.is_null()) {
            return Err(anyhow::anyhow!(
                "Composio error: {}",
                truncate_error(&err.to_string())
            ));
        }
        Ok(envelope
            .get_mut("data")
            .map(Value::take)
            .unwrap_or(Value::Null))
    }
}

/// Build the request body for Composio's `proxy-execute` endpoint, which makes
/// an authenticated HTTP call to the connected toolkit (Gmail) on our behalf.
pub(super) fn build_composio_proxy_payload(
    cfg: &ComposioConfig,
    method: &str,
    url: &str,
    body: Option<Value>,
) -> Value {
    let mut payload = json!({
        "endpoint": url,
        "method": method,
    });
    if let Some(b) = body {
        payload["body"] = b;
    }
    if let Some(account) = &cfg.connected_account_id {
        payload["connected_account_id"] = Value::String(account.clone());
    }
    if let Some(user) = &cfg.user_id {
        payload["user_id"] = Value::String(user.clone());
    }
    payload
}

pub(super) fn truncate_error(text: &str) -> String {
    const MAX: usize = 400;
    let trimmed = text.trim();
    if trimmed.len() <= MAX {
        trimmed.to_string()
    } else {
        format!("{}…", &trimmed[..MAX])
    }
}
