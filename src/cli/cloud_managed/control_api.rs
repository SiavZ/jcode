// Purpose: Send signed-in requests to the machine API and explain its errors.
// Invariants: One HTTP client serves the whole process. Requests run outside the async runtime.
// Outbound module/file tree:
// src/cli/cloud_managed/control_api.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── src/cli/cloud_managed.rs
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::time::Duration;

use super::DEFAULT_API_BASE;

#[derive(Debug, Deserialize, Serialize, Default)]
pub(crate) struct Reply {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub host_keys: Vec<String>,
    #[serde(default)]
    pub usage: Option<Usage>,
}

#[derive(Debug, Deserialize, Serialize, Default)]
pub(crate) struct Usage {
    #[serde(default)]
    pub used_seconds: u64,
    #[serde(default)]
    pub allowance_seconds: u64,
}

#[derive(Debug, Deserialize)]
struct ErrorReply {
    error: ErrorBody,
}

#[derive(Debug, Deserialize)]
struct ErrorBody {
    code: String,
    message: String,
}

pub(super) struct Account {
    pub(super) key: String,
    pub(super) base: String,
}

pub(super) fn account() -> Result<Account> {
    let key = crate::subscription_catalog::configured_api_key()
        .filter(|k| !k.trim().is_empty())
        .with_context(crate::subscription_catalog::cloud_account_required_message)?;
    let base = crate::subscription_catalog::configured_api_base()
        .unwrap_or_else(|| DEFAULT_API_BASE.into());
    // The account key goes with every request, so never pick another server for it.
    if !base.starts_with("https://") {
        bail!(
            "{} must be an https:// address for Jcode Cloud. Correct it, or remove it to use {DEFAULT_API_BASE}",
            crate::subscription_catalog::JCODE_API_BASE_ENV
        );
    }
    Ok(Account {
        key: key.trim().to_string(),
        base: base.trim_end_matches('/').to_string(),
    })
}

/// Run blocking HTTP off any async runtime the caller may be inside.
pub(super) fn off_runtime<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| scope.spawn(f).join().expect("cloud API thread panicked"))
}

pub(super) fn request(method: &str, path: &str, body: Option<serde_json::Value>) -> Result<Reply> {
    request_json(method, path, body)
}

/// One HTTP client for the life of the process.
///
/// Building a client loads the system certificate store, which is a few
/// hundred file opens. `connect` polls every [`POLL_INTERVAL`] for up to
/// [`PROVISION_DEADLINE`], so a client per request made every waiting
/// `jcode cloud proxy` re-read the whole store on each poll. Must be called
/// off the async runtime, like every use of the blocking client.
pub(super) fn api_client() -> Result<&'static reqwest::blocking::Client> {
    static CLIENT: std::sync::OnceLock<reqwest::blocking::Client> = std::sync::OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(40))
        .user_agent(format!("jcode/{}", env!("CARGO_PKG_VERSION")))
        .build()?;
    Ok(CLIENT.get_or_init(|| client))
}

pub(in crate::cli) fn request_json<T: serde::de::DeserializeOwned + Send>(
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<T> {
    let account = account()?;
    let url = format!("{}/{}", account.base, path);
    off_runtime(move || {
        let client = api_client()?;
        let mut req = match method {
            "POST" => client.post(&url),
            "GET" => client.get(&url),
            "DELETE" => client.delete(&url),
            _ => bail!("unsupported cloud request method"),
        }
        .bearer_auth(&account.key);
        if let Some(body) = body {
            req = req.json(&body);
        }
        let response = req
            .send()
            .context("could not reach Jcode Cloud (check your network or DNS connection)")?;
        let status = response.status();
        let text = response.text()?;
        if status.is_success() {
            return serde_json::from_str(&text).context("unexpected Jcode Cloud reply");
        }
        let message = match serde_json::from_str::<ErrorReply>(&text) {
            Ok(reply) => describe_error(status.as_u16(), &reply.error.code, &reply.error.message),
            Err(_) => format!("Jcode Cloud request failed (HTTP {status})"),
        };
        bail!(message)
    })
}

pub(super) fn describe_error(status: u16, code: &str, message: &str) -> String {
    match (status, code) {
        (401, _) => crate::subscription_catalog::cloud_sign_in_expired_message(),
        (402, "cloud_not_entitled") => crate::subscription_catalog::cloud_not_entitled_message(),
        _ => message.to_string(),
    }
}

pub(crate) fn status() -> Result<Reply> {
    request("GET", "cloud/host", None)
}

pub(crate) fn stop() -> Result<Reply> {
    request("POST", "cloud/host/stop", Some(serde_json::json!({})))
}
