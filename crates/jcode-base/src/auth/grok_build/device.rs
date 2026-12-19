// Purpose: Request an xAI device challenge and poll for an approved login before storing the grant.
// Invariants: Honor the challenge lifetime and slowdown responses and propagate terminal token errors.
// Outbound module/file tree:
// crates/jcode-base/src/auth/grok_build/device.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/grok_build/device.rs
// └── crates/jcode-base/src/auth/grok_build.rs
use super::*;

#[derive(Clone, Debug, Deserialize)]
pub struct DeviceAuthorization {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: Option<String>,
    pub expires_in: u64,
    #[serde(default = "default_poll_interval")]
    pub interval: u64,
}

fn default_poll_interval() -> u64 {
    5
}

/// Start the xAI OAuth device flow with the Grok CLI client id.
pub async fn initiate_device_login(client: &reqwest::Client) -> Result<DeviceAuthorization> {
    oauth_headers(client.post(format!("{OAUTH_ISSUER}/oauth2/device/code")))
        .form(&[
            ("client_id", OAUTH_CLIENT_ID),
            ("scope", OAUTH_SCOPES),
            ("referrer", "grok-build"),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .context("invalid xAI device authorization response")
}

/// Poll the device flow until approved and persist the resulting tokens.
pub async fn complete_device_login(
    client: &reqwest::Client,
    authorization: &DeviceAuthorization,
) -> Result<()> {
    let deadline = tokio::time::Instant::now()
        + std::time::Duration::from_secs(authorization.expires_in.max(600));
    let mut interval = authorization.interval.max(1);
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
        if tokio::time::Instant::now() >= deadline {
            bail!("xAI device authorization expired");
        }
        let response = oauth_headers(client.post(format!("{OAUTH_ISSUER}/oauth2/token")))
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", authorization.device_code.as_str()),
                ("client_id", OAUTH_CLIENT_ID),
            ])
            .send()
            .await?;
        let status = response.status();
        let body = response.bytes().await?;
        if status.is_success() {
            let tokens: TokenResponse =
                serde_json::from_slice(&body).context("invalid xAI token response")?;
            let path = auth_json_path().context("No home directory for Grok credentials")?;
            return store_tokens(&path, tokens, None);
        }
        let error: TokenError = serde_json::from_slice(&body)
            .with_context(|| format!("xAI token request failed with {status}"))?;
        match error.error.as_str() {
            "authorization_pending" => continue,
            "slow_down" => {
                interval += 5;
                continue;
            }
            _ => bail!(
                "xAI login failed: {}",
                error.error_description.unwrap_or(error.error)
            ),
        }
    }
}
