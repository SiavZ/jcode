// Purpose: List cloud session metadata, post bounded transcript chunks and delete the remote inventory.
// Invariants: Filter invalid IDs and non-cloud rows. Report status labels without response text and bound HTTP/1 body draining.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: Jcode mobile API [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_http_tests.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync_diagnostics_tests.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_http_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
use super::*;

/// Session metadata returned by the account's mobile transcript API.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncedSession {
    pub session_id: String,
    pub title: Option<String>,
    pub source: String,
    pub host: Option<String>,
    pub cwd: Option<String>,
    pub updated_at: Option<String>,
    pub created_at: Option<String>,
}

/// Bounded account inventory read for UI background workers.
pub async fn discover_cloud_sessions() -> Result<Vec<SyncedSession>> {
    let client = reqwest::Client::new();
    tokio::time::timeout(Duration::from_secs(8), list_cloud_sessions(&client))
        .await
        .context("mobile session discovery timed out")?
}

/// List cloud sessions synced to the configured Jcode account.
pub async fn list_cloud_sessions(client: &reqwest::Client) -> Result<Vec<SyncedSession>> {
    let api_key = crate::subscription_catalog::configured_api_key()
        .context("no Jcode account credential is configured")?;
    list_cloud_sessions_with_endpoint(client, &subscription_api::configured_api_base(), &api_key)
        .await
}

pub(super) async fn list_cloud_sessions_with_endpoint(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
) -> Result<Vec<SyncedSession>> {
    let mut timing = SyncTiming::new("http_list");
    timing.outcome = "error";
    #[derive(Deserialize)]
    struct SessionsResponse {
        sessions: Vec<SyncedSession>,
    }

    let response = client
        .get(format!(
            "{}/mobile/sessions",
            api_base.trim_end_matches('/')
        ))
        .query(&[("limit", "500")])
        .bearer_auth(api_key)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .context("mobile session listing failed")?
        .error_for_status()
        .context("mobile session listing returned an error")?;
    let response: SessionsResponse = response
        .json()
        .await
        .context("invalid mobile session listing response")?;
    timing.outcome = "success";
    Ok(response
        .sessions
        .into_iter()
        .filter(|session| session.source == "cloud" && valid_session_id(&session.session_id))
        .collect())
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct UploadBody<'a> {
    pub(super) title: Option<&'a str>,
    pub(super) source: &'static str,
    pub(super) host: Option<String>,
    pub(super) cwd: Option<&'a str>,
    pub(super) model: Option<&'a str>,
    pub(super) created_at: String,
    pub(super) updated_at: String,
    /// On-disk transcript size, so the phone can estimate tokens like cloud rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) transcript_bytes: Option<u64>,
    /// Cumulative built-in edit counters from `sessions/edit-stats/<id>.json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) edit_stats: Option<serde_json::Value>,
    /// Top-level todos, plan intent and (for compact snapshots) exact progress.
    #[serde(flatten)]
    pub(super) todos: Option<&'a todo_payload::Snapshot>,
    pub(super) messages: &'a [WireMessage],
}

pub(super) fn upload_bytes(body: &UploadBody<'_>) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(body)?;
    // Last line of defense if the schema or serializer changes. Never POST
    // an oversized request or treat an unsent message as acknowledged.
    anyhow::ensure!(bytes.len() <= MAX_UPLOAD_BYTES, "mobile upload too large");
    Ok(bytes)
}

// Fixed labels distinguish actionable failures without logging response bodies,
// account identity, endpoint URLs, or credentials.
pub(super) fn upload_http_outcome(status: reqwest::StatusCode) -> &'static str {
    match status.as_u16() {
        401 => "unauthorized",
        403 => "forbidden",
        404 => "route_missing",
        413 => "payload_too_large",
        429 => "rate_limited",
        500..=599 => "server_error",
        _ => "http_error",
    }
}

pub(super) async fn upload(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
    session_id: &str,
    body: &UploadBody<'_>,
) -> Result<()> {
    let mut timing = SyncTiming::new("http_upload");
    timing.outcome = "transport_error";
    let url = format!(
        "{}/mobile/sessions/{}",
        api_base.trim_end_matches('/'),
        session_id
    );
    let bytes = upload_bytes(body)?;
    let response = client
        .post(url)
        .bearer_auth(api_key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(bytes)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .inspect_err(|error| {
            timing.outcome = if error.is_timeout() {
                "timeout"
            } else if error.is_connect() {
                "connect_error"
            } else {
                "transport_error"
            };
        })
        .context("mobile sync upload failed")?;
    let status = response.status();
    if !status.is_success() {
        timing.outcome = upload_http_outcome(status);
        // Response bodies can echo private content or credentials.
        anyhow::bail!("mobile sync upload returned {status}");
    }
    // Dropping an unread HTTP/1 body closes the pooled connection. HTTP/2
    // streams can be cancelled without sacrificing their shared connection.
    if matches!(
        response.version(),
        reqwest::Version::HTTP_10 | reqwest::Version::HTTP_11
    ) {
        drain_upload_response(response).await;
    }
    timing.outcome = "success";
    Ok(())
}

pub(super) const UPLOAD_RESPONSE_DRAIN_LIMIT: usize = 64 * 1024;
const UPLOAD_RESPONSE_DRAIN_TIMEOUT: Duration = Duration::from_millis(100);

pub(super) async fn drain_upload_response(mut response: reqwest::Response) -> &'static str {
    let mut timing = SyncTiming::new("http_upload_body");
    // The server has already accepted the upload. A broken, oversized or slow
    // acknowledgment must not turn success into a retry of accepted messages.
    timing.outcome = match tokio::time::timeout(UPLOAD_RESPONSE_DRAIN_TIMEOUT, async {
        let mut bytes = 0usize;
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    bytes = bytes.saturating_add(chunk.len());
                    if bytes > UPLOAD_RESPONSE_DRAIN_LIMIT {
                        return "size_limit";
                    }
                }
                Ok(None) => return "success",
                Err(_) => return "read_error",
            }
        }
    })
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => "timeout",
    };
    timing.outcome
}

/// Delete everything this account has stored for mobile.
pub async fn wipe_remote(client: &reqwest::Client) -> Result<()> {
    let mut timing = SyncTiming::new("http_wipe");
    timing.outcome = "error";
    let api_key = crate::subscription_catalog::configured_api_key()
        .context("no Jcode account credential is configured")?;
    let url = format!(
        "{}/mobile/sessions",
        subscription_api::configured_api_base().trim_end_matches('/')
    );
    let response = client
        .delete(url)
        .bearer_auth(api_key)
        .timeout(Duration::from_secs(30))
        .send()
        .await?;
    if !response.status().is_success() {
        timing.outcome = "http_error";
        anyhow::bail!("server returned {}", response.status());
    }
    timing.outcome = "success";
    Ok(())
}
