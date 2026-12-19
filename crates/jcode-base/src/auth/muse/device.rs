// Purpose: Obtain and validate a device challenge, poll for approval and mint a subscription credential.
// Invariants: Bound response size, reject foreign verification and API hosts and require verified active subscription status.
// Outbound module/file tree:
// crates/jcode-base/src/auth/muse/device.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/muse/device.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/muse/store.rs
// ├── crates/jcode-base/src/auth/muse_tests.rs
// └── crates/jcode-base/src/auth/muse_tests/polling.rs
use super::*;

#[derive(Debug, Deserialize)]
struct DeviceAuthorizationResponse {
    #[serde(default)]
    device_code: Option<String>,
    #[serde(default)]
    user_code: Option<String>,
    #[serde(default)]
    verification_uri: Option<String>,
    #[serde(default)]
    verification_uri_complete: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    interval: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct DeviceTokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// Observed mint response shape (community-client contract, see module docs).
/// Only the fields we gate on are modeled; unknown fields are ignored.
#[derive(Debug, Deserialize)]
struct MintResponse {
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    user_full_name: Option<String>,
    #[serde(default)]
    user_email: Option<String>,
    #[serde(default)]
    require_payment: Option<bool>,
    #[serde(default)]
    is_subs_active: Option<bool>,
    #[serde(default)]
    subs_tier_id: Option<String>,
    #[serde(default)]
    subs_tier_name: Option<String>,
    #[serde(default)]
    subs_usage: Option<MintSubsUsage>,
}

#[derive(Debug, Deserialize)]
struct MintSubsUsage {
    #[serde(default)]
    window: Option<MintUsageWindow>,
    #[serde(default)]
    weekly: Option<MintUsageWeekly>,
    #[serde(default)]
    tier: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MintUsageWindow {
    #[serde(default)]
    used_percent: Option<f64>,
    #[serde(default)]
    window_duration_mins: Option<i64>,
    #[serde(default)]
    resets_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct MintUsageWeekly {
    #[serde(default)]
    used_percent: Option<f64>,
    #[serde(default)]
    resets_at: Option<i64>,
}

#[cfg(test)]
#[derive(Debug, Clone)]
struct TestEndpoints {
    auth_base: String,
    api_base: String,
}

#[cfg(test)]
static TEST_ENDPOINTS: std::sync::Mutex<Option<TestEndpoints>> = std::sync::Mutex::new(None);

/// Point this module at loopback stubs. Test-only: production always uses the
/// first-party hosts.
#[cfg(test)]
pub(crate) fn set_test_endpoints(auth_base: &str, api_base: &str) -> TestEndpointGuard {
    *TEST_ENDPOINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(TestEndpoints {
        auth_base: auth_base.to_string(),
        api_base: api_base.to_string(),
    });
    TestEndpointGuard
}

#[cfg(test)]
pub(crate) struct TestEndpointGuard;

#[cfg(test)]
impl Drop for TestEndpointGuard {
    fn drop(&mut self) {
        *TEST_ENDPOINTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

#[cfg(test)]
fn test_endpoints() -> Option<TestEndpoints> {
    TEST_ENDPOINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn device_authorization_url() -> String {
    #[cfg(test)]
    if let Some(endpoints) = test_endpoints() {
        return format!("{}{DEVICE_AUTHORIZATION_PATH}", endpoints.auth_base);
    }
    format!("{AUTH_HOST}{DEVICE_AUTHORIZATION_PATH}")
}

fn device_token_url() -> String {
    #[cfg(test)]
    if let Some(endpoints) = test_endpoints() {
        return format!("{}{DEVICE_TOKEN_PATH}", endpoints.api_base);
    }
    format!("{AUTH_HOST}{DEVICE_TOKEN_PATH}")
}

fn mint_url() -> String {
    #[cfg(test)]
    if let Some(endpoints) = test_endpoints() {
        return format!("{}/muse-code/key", endpoints.api_base);
    }
    MINT_URL.to_string()
}

#[cfg(test)]
fn is_loopback_host(host: Option<&str>) -> bool {
    matches!(host, Some("127.0.0.1") | Some("::1") | Some("localhost"))
}

/// The server-supplied verification page must be first-party HTTPS, except in
/// tests where an active loopback override may serve plain HTTP loopback.
fn verification_url_allowed(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    #[cfg(test)]
    if test_endpoints().is_some()
        && parsed.scheme() == "http"
        && is_loopback_host(parsed.host_str())
    {
        return true;
    }
    parsed.scheme() == "https" && parsed.host_str() == Some("auth.meta.com")
}

fn validate_challenge(challenge: &DeviceChallenge) -> Result<()> {
    if challenge.device_code.trim().is_empty() {
        anyhow::bail!("Muse device challenge carries an empty device code");
    }
    if challenge.user_code.trim().is_empty() {
        anyhow::bail!("Muse device challenge carries an empty user code");
    }
    if challenge.verification_uri.trim().is_empty() {
        anyhow::bail!("Muse device challenge carries an empty verification URI");
    }
    if !verification_url_allowed(&challenge.verification_uri) {
        anyhow::bail!("Muse verification URI is not a first-party https://auth.meta.com page");
    }
    if let Some(complete) = challenge.verification_uri_complete.as_deref()
        && !complete.trim().is_empty()
        && !verification_url_allowed(complete)
    {
        anyhow::bail!(
            "Muse verification-complete URI is not a first-party https://auth.meta.com page"
        );
    }
    Ok(())
}

/// Read a bounded JSON body so an oversized response cannot exhaust memory.
///
/// Chunks are streamed with a hard byte bound: the full body is never
/// buffered past `MAX_BODY_LEN`. The body is only used for parsing; it is
/// never embedded in errors.
async fn read_bounded_json<T>(mut response: reqwest::Response) -> Result<T>
where
    T: serde::de::DeserializeOwned,
{
    let mut buffered = Vec::new();
    loop {
        let chunk = response.chunk().await.context("Muse request failed")?;
        let Some(bytes) = chunk else {
            break;
        };
        if buffered.len().saturating_add(bytes.len()) > MAX_BODY_LEN {
            anyhow::bail!("Muse response exceeded size limit");
        }
        buffered.extend_from_slice(&bytes);
    }
    // Drop serde's value-specific error detail: it can echo attacker-supplied
    // body values into the anyhow chain.
    serde_json::from_slice(&buffered)
        .map_err(|_| anyhow::anyhow!("Muse response was not valid JSON/expected shape"))
}

/// Start the RFC 8628 device flow: `POST {auth}/oidc/device/authorization/`
/// with only `client_id` (mirrors the official launcher: no scope).
pub async fn begin_login(client: &reqwest::Client) -> Result<DeviceChallenge> {
    ensure_enabled()?;
    let response = client
        .post(device_authorization_url())
        .form(&[("client_id", MUSE_CLIENT_ID)])
        .send()
        .await
        .context("Muse sign-in could not be started")?;
    if response.status().is_redirection() {
        anyhow::bail!("Muse sign-in service redirected the request; not following it");
    }
    if !response.status().is_success() {
        let status = response.status();
        anyhow::bail!("Muse sign-in could not be started (HTTP {status})");
    }
    let parsed: DeviceAuthorizationResponse = read_bounded_json(response).await?;
    let device_code = parsed.device_code.unwrap_or_default();
    let user_code = parsed.user_code.unwrap_or_default();
    let verification_uri = parsed.verification_uri.unwrap_or_default();
    if device_code.trim().is_empty() || user_code.trim().is_empty() {
        anyhow::bail!("Muse sign-in response carried no usable device code");
    }
    if !verification_url_allowed(&verification_uri) {
        anyhow::bail!("Muse verification URI is not a first-party https://auth.meta.com page");
    }
    let verification_uri_complete = parsed
        .verification_uri_complete
        .filter(|uri| !uri.trim().is_empty() && verification_url_allowed(uri));
    // Mirror the launcher clamps: lifetime into 60..=1800s. Interval is
    // bounded to 1..=3600s so a rogue/malicious server cannot make callers
    // sleep unbounded (or divide/poll at zero); default 5s when omitted.
    let expires_in = parsed.expires_in.unwrap_or(900).clamp(60, 1800);
    let interval = parsed
        .interval
        .filter(|value| (1..=3600).contains(value))
        .unwrap_or(5) as u64;
    let challenge = DeviceChallenge {
        device_code,
        user_code,
        verification_uri,
        verification_uri_complete,
        expires_in,
        interval,
    };
    validate_challenge(&challenge)?;
    Ok(challenge)
}

/// Poll once for the device token. Performs exactly one token request and
/// never sleeps; on approval it mints the subscription key and returns
/// [`PollOutcome::Approved`]. This function never persists anything: the
/// caller owns persistence and must call [`save_credentials`] explicitly
/// after its own cancellation checks, so a `/cancel` can never leave
/// signed-in credentials behind.
pub async fn poll_login(
    client: &reqwest::Client,
    challenge: &DeviceChallenge,
) -> Result<PollOutcome> {
    ensure_enabled()?;
    validate_challenge(challenge)?;
    poll_login_by_code(client, &challenge.device_code, challenge.interval).await
}

/// Single poll attempt for a raw device code (for scriptable-pending flows
/// that persist only the code and interval, not the full [`DeviceChallenge`]).
pub async fn poll_login_by_code(
    client: &reqwest::Client,
    device_code: &str,
    interval_secs: u64,
) -> Result<PollOutcome> {
    ensure_enabled()?;
    if device_code.trim().is_empty() {
        anyhow::bail!("Muse device code cannot be empty");
    }
    let safe_interval = if interval_secs == 0 { 5 } else { interval_secs };
    let response = client
        .post(device_token_url())
        .form(&[
            ("grant_type", DEVICE_CODE_GRANT),
            ("device_code", device_code),
            ("client_id", MUSE_CLIENT_ID),
        ])
        .send()
        .await
        .context("Muse sign-in poll failed")?;
    if response.status().is_redirection() {
        anyhow::bail!("Muse sign-in service redirected the request; not following it");
    }
    let status = response.status();
    let parsed: DeviceTokenResponse = read_bounded_json(response).await?;
    if status.is_success() {
        if let Some(token) = parsed.access_token.filter(|token| !token.trim().is_empty()) {
            let credentials = mint_credentials(client, &token).await?;
            return Ok(PollOutcome::Approved(credentials));
        }
        if parsed.error.as_deref().is_none() {
            anyhow::bail!("Muse sign-in response carried no usable token");
        }
    }
    match parsed.error.as_deref() {
        Some("authorization_pending") => Ok(PollOutcome::Pending),
        Some("slow_down") => Ok(PollOutcome::SlowDown {
            retry_after: safe_interval.saturating_add(5),
        }),
        Some("access_denied") => Ok(PollOutcome::Denied),
        Some("expired_token") => Ok(PollOutcome::Expired),
        Some(_) => anyhow::bail!("Muse sign-in failed (HTTP {status})"),
        None => anyhow::bail!("Muse sign-in failed (HTTP {status})"),
    }
}

/// Exchange a device OAuth access token for a subscription API key using the
/// observed mint contract (`POST https://api.meta.ai/muse-code/key`, Bearer
/// token, JSON body `{}`). Fails closed on revoked logins, inactive
/// subscriptions, payment requirements, unknown billing flags, or an
/// unexpected `base_url`. Does not persist anything; see [`save_credentials`].
pub async fn mint_credentials(
    client: &reqwest::Client,
    access_token: &str,
) -> Result<MuseCredentials> {
    ensure_enabled()?;
    if access_token.trim().is_empty() {
        anyhow::bail!("Muse access token cannot be empty");
    }
    let response = client
        .post(mint_url())
        .bearer_auth(access_token.trim())
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .await
        .context("Muse key mint failed")?;
    if response.status().is_redirection() {
        anyhow::bail!("Muse key service redirected the request; not following it");
    }
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        anyhow::bail!("Muse saved login is no longer valid; run login again");
    }
    if !status.is_success() {
        anyhow::bail!("Muse key mint failed (HTTP {status})");
    }
    let parsed: MintResponse = read_bounded_json(response).await?;
    let api_key = parsed.api_key.unwrap_or_default();
    if api_key.trim().is_empty() {
        anyhow::bail!("Muse key mint returned an empty api key");
    }
    match parsed.base_url.as_deref() {
        Some(EXPECTED_API_BASE_URL) => {}
        _ => anyhow::bail!("Muse key mint returned an unexpected base URL"),
    }
    // Fail closed on billing: only an explicitly active subscription with an
    // explicitly absent payment requirement may produce a key. Absent flags
    // also fail closed (unknown response shapes must not silently pass), and
    // there is no pay-as-you-go fallback anywhere in this module.
    if parsed.is_subs_active != Some(true) {
        anyhow::bail!("Muse subscription is not active; refusing to store a key");
    }
    if parsed.require_payment != Some(false) {
        anyhow::bail!("Muse subscription payment status unverified; refusing to store a key");
    }
    Ok(MuseCredentials {
        api_key,
        access_token: access_token.trim().to_string(),
        base_url: EXPECTED_API_BASE_URL.to_string(),
        user_email: parsed.user_email.filter(|value| !value.trim().is_empty()),
        user_full_name: parsed
            .user_full_name
            .filter(|value| !value.trim().is_empty()),
        is_subs_active: true,
        minted_at_ms: chrono::Utc::now().timestamp_millis(),
        subs_usage: Some(usage_snapshot(
            parsed.subs_usage.as_ref(),
            parsed.subs_tier_name.as_deref(),
            parsed.subs_tier_id.as_deref(),
        )),
    })
}

/// Build the stored usage snapshot, preferring the structured `subs_usage`
/// tier and falling back to the top-level `subs_tier_name`/`subs_tier_id`
/// fields when the nested object omits it.
fn usage_snapshot(
    usage: Option<&MintSubsUsage>,
    tier_name: Option<&str>,
    tier_id: Option<&str>,
) -> SubsUsage {
    let tier = usage
        .and_then(|usage| usage.tier.as_deref())
        .filter(|tier| !tier.trim().is_empty())
        .or_else(|| tier_name.filter(|name| !name.trim().is_empty()))
        .or_else(|| tier_id.filter(|id| !id.trim().is_empty()))
        .map(str::to_string);
    SubsUsage {
        window_used_percent: usage
            .and_then(|usage| usage.window.as_ref().and_then(|window| window.used_percent)),
        window_duration_mins: usage.and_then(|usage| {
            usage
                .window
                .as_ref()
                .and_then(|window| window.window_duration_mins)
        }),
        window_resets_at: usage
            .and_then(|usage| usage.window.as_ref().and_then(|window| window.resets_at)),
        weekly_used_percent: usage
            .and_then(|usage| usage.weekly.as_ref().and_then(|weekly| weekly.used_percent)),
        weekly_resets_at: usage
            .and_then(|usage| usage.weekly.as_ref().and_then(|weekly| weekly.resets_at)),
        tier,
    }
}
