// Purpose: Start device or email login, poll approvals and exchange sign-in proofs.
// Invariants: Classify pending and rejected responses without including private response bodies in errors.
// Outbound module/file tree:
// crates/jcode-base/src/subscription_api/login.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_api/login/device_authorization_request_tests.rs
// ├── crates/jcode-base/src/subscription_api/login/login_request_tests.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── external: Jcode account API [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/subscription_api/login.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_api/login/device_authorization_request_tests.rs
// ├── crates/jcode-base/src/subscription_api/login/login_request_tests.rs
// └── crates/jcode-base/src/subscription_api_tests.rs
use super::*;

#[derive(Debug, Deserialize)]
struct DeviceAuthorizationWire {
    #[serde(default)]
    device_code: Option<String>,
    #[serde(default)]
    flow_id: Option<String>,
    #[serde(default)]
    verification_uri: Option<String>,
    #[serde(default)]
    verification_uri_complete: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    interval: Option<u64>,
    /// Legacy field. Its presence gives a specific compatibility error.
    #[serde(default)]
    verify_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApprovedAccountKeyWire {
    api_key: String,
    account_id: String,
    email: String,
    tier: String,
    status: String,
}

#[derive(Serialize)]
struct DeviceAuthorizationRequest {
    client_name: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_tier: Option<&'static str>,
}

impl DeviceAuthorizationRequest {
    fn new(requested_tier: Option<JcodeTier>) -> Self {
        Self {
            client_name: "jcode-cli",
            requested_tier: requested_tier.map(JcodeTier::as_str),
        }
    }
}

pub async fn request_device_authorization(
    client: &reqwest::Client,
    api_base: &str,
    requested_tier: Option<JcodeTier>,
) -> std::result::Result<DeviceAuthorization, AccountApiError> {
    let url = endpoint_url(api_base, "auth/device");
    let response = client
        .post(url)
        .json(&DeviceAuthorizationRequest::new(requested_tier))
        .timeout(DEVICE_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let status = response.status();
    let body = response.text().await.map_err(offline)?;
    if !status.is_success() {
        return Err(match status {
            StatusCode::UNAUTHORIZED => AccountApiError::Unauthorized,
            StatusCode::FORBIDDEN => AccountApiError::Forbidden,
            StatusCode::NOT_FOUND => AccountApiError::LegacyBackend,
            _ => AccountApiError::Http {
                status: status.as_u16(),
                code: error_code(&body),
            },
        });
    }

    let wire: DeviceAuthorizationWire = serde_json::from_str(&body)
        .map_err(|_| AccountApiError::InvalidResponse("malformed device authorization JSON"))?;
    if wire.verify_url.is_some() && wire.verification_uri_complete.is_none() {
        return Err(AccountApiError::LegacyBackend);
    }
    let required = |value: Option<String>, detail| {
        value
            .filter(|value| !value.trim().is_empty())
            .ok_or(AccountApiError::InvalidResponse(detail))
    };
    Ok(DeviceAuthorization {
        device_code: required(wire.device_code, "missing device_code")?,
        flow_id: required(wire.flow_id, "missing flow_id")?,
        verification_uri: required(wire.verification_uri, "missing verification_uri")?,
        verification_uri_complete: required(
            wire.verification_uri_complete,
            "missing verification_uri_complete",
        )?,
        expires_in: wire.expires_in.unwrap_or(600).clamp(1, 3600),
        interval: wire.interval.unwrap_or(3).clamp(1, 60),
    })
}

#[derive(Serialize)]
struct DeviceTokenRequest<'a> {
    device_code: &'a str,
}

#[derive(Serialize)]
struct EmailCodeStartRequest<'a> {
    client_name: &'static str,
    email: &'a str,
}

impl<'a> EmailCodeStartRequest<'a> {
    fn new(email: &'a str) -> Self {
        Self {
            client_name: "jcode-cli",
            email: email.trim(),
        }
    }
}

// Keep fields in the sorted order emitted by the legacy JSON maps.
#[derive(Serialize)]
struct EmailCodeVerifyRequest<'a> {
    code: &'a str,
    login_token: &'a str,
}

impl<'a> EmailCodeVerifyRequest<'a> {
    fn new(login_token: &'a str, code: &'a str) -> Self {
        Self {
            code: code.trim(),
            login_token,
        }
    }
}

pub async fn poll_device_token_once(
    client: &reqwest::Client,
    api_base: &str,
    device_code: &str,
) -> std::result::Result<TokenPollOutcome, AccountApiError> {
    let url = endpoint_url(api_base, "auth/token");
    let response = client
        .post(url)
        .json(&DeviceTokenRequest { device_code })
        .timeout(DEVICE_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let status = response.status();
    let retry_after = response.headers().get(RETRY_AFTER).and_then(|value| {
        let Ok(seconds) = value.to_str() else {
            return None;
        };
        let Ok(seconds) = seconds.parse::<u64>() else {
            return None;
        };
        Some(Duration::from_secs(seconds))
    });
    let body = response.text().await.map_err(offline)?;

    if status == StatusCode::TOO_MANY_REQUESTS {
        return Ok(TokenPollOutcome::SlowDown { retry_after });
    }
    if status.as_u16() == 428 || status == StatusCode::ACCEPTED {
        return Ok(TokenPollOutcome::Pending);
    }
    if status.is_success() {
        if matches!(
            error_code(&body).as_deref(),
            Some("authorization_pending" | "pending")
        ) {
            return Ok(TokenPollOutcome::Pending);
        }
        let approved: ApprovedAccountKeyWire = serde_json::from_str(&body)
            .map_err(|_| AccountApiError::InvalidResponse("malformed approved token JSON"))?;
        if approved.api_key.trim().is_empty() {
            return Err(AccountApiError::InvalidResponse("empty api_key"));
        }
        return Ok(TokenPollOutcome::Approved(ApprovedAccountKey {
            api_key: approved.api_key,
            account_id: approved.account_id,
            email: approved.email,
            tier: approved.tier,
            status: approved.status,
        }));
    }

    let code = error_code(&body);
    match code.as_deref() {
        Some("authorization_pending" | "pending") => Ok(TokenPollOutcome::Pending),
        Some("slow_down") => Ok(TokenPollOutcome::SlowDown { retry_after }),
        Some("expired_token" | "expired" | "expired_device_code") => Ok(TokenPollOutcome::Expired),
        Some("access_denied" | "denied") => Ok(TokenPollOutcome::Denied),
        _ if status == StatusCode::UNAUTHORIZED => Err(AccountApiError::Unauthorized),
        _ if status == StatusCode::FORBIDDEN => Err(AccountApiError::Forbidden),
        _ if status == StatusCode::NOT_FOUND => Err(AccountApiError::LegacyBackend),
        _ => Err(AccountApiError::Http {
            status: status.as_u16(),
            code,
        }),
    }
}

/// Outcome of starting a native email-code sign-in.
#[derive(Clone)]
pub struct EmailCodeStart {
    pub login_token: String,
    pub expires_in: u64,
    pub code_length: usize,
}

#[derive(Deserialize)]
struct EmailCodeStartWire {
    login_token: Option<String>,
    expires_in: Option<u64>,
    code_length: Option<usize>,
}

/// Outcome of verifying an emailed code.
#[derive(Debug, Clone)]
pub enum EmailCodeVerifyOutcome {
    Approved(ApprovedAccountKey),
    /// Wrong code. The same login may be retried.
    Incorrect {
        attempts_remaining: Option<u32>,
    },
    /// Expired, used, or locked. Start again.
    Expired,
}

/// Email the address a six-digit code. Nothing opens in a browser.
pub async fn request_email_code(
    client: &reqwest::Client,
    api_base: &str,
    email: &str,
) -> std::result::Result<EmailCodeStart, AccountApiError> {
    let response = client
        .post(endpoint_url(api_base, "auth/email/start"))
        .json(&EmailCodeStartRequest::new(email))
        .timeout(DEVICE_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let status = response.status();
    let body = response.text().await.map_err(offline)?;
    if !status.is_success() {
        return Err(match status {
            StatusCode::NOT_FOUND => AccountApiError::LegacyBackend,
            _ => AccountApiError::Http {
                status: status.as_u16(),
                code: error_code(&body),
            },
        });
    }
    let wire: EmailCodeStartWire = serde_json::from_str(&body)
        .map_err(|_| AccountApiError::InvalidResponse("malformed email code JSON"))?;
    let login_token = wire
        .login_token
        .filter(|token| !token.trim().is_empty())
        .ok_or(AccountApiError::InvalidResponse("missing login_token"))?;
    Ok(EmailCodeStart {
        login_token,
        expires_in: wire.expires_in.unwrap_or(900).clamp(1, 3600),
        code_length: wire.code_length.unwrap_or(6).clamp(4, 12),
    })
}

pub async fn verify_email_code(
    client: &reqwest::Client,
    api_base: &str,
    login_token: &str,
    code: &str,
) -> std::result::Result<EmailCodeVerifyOutcome, AccountApiError> {
    let response = client
        .post(endpoint_url(api_base, "auth/email/verify"))
        .json(&EmailCodeVerifyRequest::new(login_token, code))
        .timeout(DEVICE_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let status = response.status();
    let body = response.text().await.map_err(offline)?;
    if status.is_success() {
        let approved: ApprovedAccountKeyWire = serde_json::from_str(&body)
            .map_err(|_| AccountApiError::InvalidResponse("malformed approved token JSON"))?;
        if approved.api_key.trim().is_empty() {
            return Err(AccountApiError::InvalidResponse("empty api_key"));
        }
        return Ok(EmailCodeVerifyOutcome::Approved(ApprovedAccountKey {
            api_key: approved.api_key,
            account_id: approved.account_id,
            email: approved.email,
            tier: approved.tier,
            status: approved.status,
        }));
    }
    match error_code(&body).as_deref() {
        Some("invalid_code") => Ok(EmailCodeVerifyOutcome::Incorrect {
            attempts_remaining: match serde_json::from_str::<serde_json::Value>(&body) {
                Ok(value) => value["error"]["attempts_remaining"].as_u64(),
                Err(_) => None,
            }
            .map(|n| n.min(u32::MAX as u64) as u32),
        }),
        Some("expired_code") => Ok(EmailCodeVerifyOutcome::Expired),
        code => Err(match status {
            StatusCode::NOT_FOUND => AccountApiError::LegacyBackend,
            _ => AccountApiError::Http {
                status: status.as_u16(),
                code: code.map(str::to_owned),
            },
        }),
    }
}

/// Sign in by presenting an OIDC id token another tool on this machine holds
/// (Codex for `openai`, Gemini/Antigravity for `google`). Id tokens only
/// assert identity and cannot call any API.
pub async fn sign_in_with_token_proof(
    client: &reqwest::Client,
    api_base: &str,
    provider: &str,
    id_token: &str,
) -> std::result::Result<ApprovedAccountKey, AccountApiError> {
    let response = client
        .post(endpoint_url(api_base, "auth/token-proof"))
        .json(&serde_json::json!({
            "client_name": "jcode-cli",
            "provider": provider,
            "id_token": id_token,
        }))
        .timeout(DEVICE_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let status = response.status();
    let body = response.text().await.map_err(offline)?;
    if status.is_success() {
        let approved: ApprovedAccountKeyWire = serde_json::from_str(&body)
            .map_err(|_| AccountApiError::InvalidResponse("malformed approved token JSON"))?;
        if approved.api_key.trim().is_empty() {
            return Err(AccountApiError::InvalidResponse("empty api_key"));
        }
        return Ok(ApprovedAccountKey {
            api_key: approved.api_key,
            account_id: approved.account_id,
            email: approved.email,
            tier: approved.tier,
            status: approved.status,
        });
    }
    Err(match status {
        StatusCode::NOT_FOUND => AccountApiError::LegacyBackend,
        _ => AccountApiError::Http {
            status: status.as_u16(),
            code: error_code(&body),
        },
    })
}

#[cfg(test)]
mod device_authorization_request_tests;
#[cfg(test)]
mod login_request_tests;
