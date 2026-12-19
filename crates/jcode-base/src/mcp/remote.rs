// Purpose: Build authenticated requests, route JSON-RPC responses and release pending callers on transport failure.
// Invariants: Correlate replies by ID, bound reads and avoid replacing explicit authorization with an automatic refresh.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/rpc.rs
// ├── crates/jcode-base/src/mcp/remote/connection.rs
// ├── crates/jcode-base/src/mcp/remote/post.rs
// ├── crates/jcode-base/src/mcp/remote/sse.rs
// ├── crates/jcode-base/src/mcp/remote_tests.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/remote/connection.rs
// ├── crates/jcode-base/src/mcp/remote/post.rs
// ├── crates/jcode-base/src/mcp/remote/sse.rs
// ├── crates/jcode-base/src/mcp/remote/transport_tests.rs
// └── crates/jcode-base/src/mcp/remote_tests.rs
//! Remote MCP transports: Streamable HTTP (MCP spec 2025-03-26+) and the
//! legacy HTTP+SSE transport (spec 2024-11-05).
//!
//! Both plug into the same [`super::client::McpHandle`] machinery the stdio
//! transport uses: the handle pushes serialized JSON-RPC messages into an mpsc
//! channel and waits on a `pending` map keyed by request id. Here a worker task
//! drains that channel and delivers each message over HTTP, then routes every
//! JSON-RPC response it receives (plain JSON body or SSE stream) back into the
//! `pending` map. Nothing above this module needs to know the transport.
//!
//! Authorization: a static `Authorization` header from the server config wins.
//! Otherwise a stored OAuth token from `jcode mcp login` is attached, and a 401
//! triggers one refresh-and-retry. When no usable credential exists the request
//! fails fast with an actionable "run login" message. Connecting never opens a
//! browser on its own, so background startup can never block on a human.

use super::oauth;
use super::protocol::{JsonRpcError, JsonRpcResponse, McpServerConfig, RemoteTransport};
use anyhow::{Context, Result, bail};
use futures::StreamExt;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, Notify, mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};

pub(super) type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>>;

const SESSION_HEADER: &str = "mcp-session-id";
const PROTOCOL_HEADER: &str = "mcp-protocol-version";
/// How long legacy SSE waits for the server's `endpoint` event.
const SSE_ENDPOINT_TIMEOUT: Duration = Duration::from_secs(30);
/// JSON-RPC error code used for transport-level failures we synthesize.
const TRANSPORT_ERROR_CODE: i64 = -32000;
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_ERROR_BYTES: usize = 8 * 1024;
const MAX_CONCURRENT_REQUESTS: usize = 32;

/// Shared state for one remote connection.
pub(super) struct RemoteState {
    name: String,
    url: reqwest::Url,
    /// Config-provided headers (already env-expanded).
    static_headers: HeaderMap,
    /// True when the config supplies its own `Authorization` header; OAuth is
    /// then never consulted.
    static_auth: bool,
    /// Current OAuth bearer token, if any.
    bearer: std::sync::RwLock<Option<String>>,
    session_id: std::sync::RwLock<Option<String>>,
    protocol_version: std::sync::RwLock<Option<String>>,
    /// Legacy SSE: the POST endpoint announced by the server.
    post_endpoint: std::sync::RwLock<Option<reqwest::Url>>,
    pending: Pending,
    closed: Arc<AtomicBool>,
    stop: Notify,
    request_timeout: Duration,
    /// Set when the server rejected the Streamable HTTP `initialize` POST in a
    /// way that indicates a legacy SSE-only server (400/404/405).
    fallback_to_sse: AtomicBool,
    client: reqwest::Client,
}

impl RemoteState {
    fn auth_header(&self) -> Option<String> {
        if self.static_auth {
            return None;
        }
        self.bearer
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|token| format!("Bearer {token}"))
    }

    fn request(&self, method: reqwest::Method, url: reqwest::Url) -> reqwest::RequestBuilder {
        let mut builder = self
            .client
            .request(method, url)
            .headers(self.static_headers.clone());
        if let Some(auth) = self.auth_header() {
            builder = builder.header(AUTHORIZATION, auth);
        }
        if let Some(session) = self
            .session_id
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            builder = builder.header(SESSION_HEADER, session);
        }
        if let Some(version) = self
            .protocol_version
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            builder = builder.header(PROTOCOL_HEADER, version);
        }
        builder
    }

    /// After a 401, try to obtain a fresh OAuth token. Returns true when a new
    /// token is available and the request should be retried once.
    async fn recover_from_unauthorized(&self, failed: Option<String>) -> bool {
        if self.static_auth {
            return false;
        }
        match oauth::token_after_unauthorized_for(
            oauth::Target::server(&self.name, self.url.as_str()),
            failed.as_deref(),
        )
        .await
        {
            Ok(Some(token)) if Some(&token) != failed.as_ref() => {
                *self.bearer.write().unwrap_or_else(|p| p.into_inner()) = Some(token);
                true
            }
            Ok(_) => false,
            Err(err) => {
                crate::logging::warn(&format!(
                    "MCP [{}]: OAuth token refresh failed: {err:#}",
                    self.name
                ));
                false
            }
        }
    }

    fn unauthorized_message(&self) -> String {
        if self.static_auth {
            format!(
                "MCP server '{}' rejected the configured Authorization header (HTTP 401)",
                self.name
            )
        } else {
            format!(
                "MCP server '{name}' requires authorization. Run `jcode mcp login {name}` in a terminal, then connect again",
                name = self.name
            )
        }
    }

    /// Route one inbound JSON-RPC message (or batch) to its waiter.
    async fn dispatch(&self, value: Value) {
        match value {
            Value::Array(items) => {
                for item in items {
                    Box::pin(self.dispatch(item)).await;
                }
            }
            Value::Object(ref map) => {
                let is_response = map.contains_key("result") || map.contains_key("error");
                if !is_response {
                    // Server-initiated request or notification. We advertise no
                    // client capabilities, so there is nothing to act on.
                    crate::logging::debug(&format!(
                        "MCP [{}]: ignoring server message {}",
                        self.name,
                        map.get("method").and_then(Value::as_str).unwrap_or("?")
                    ));
                    return;
                }
                // Notifications and requests cannot impersonate response envelopes.
                if map.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
                    || map.contains_key("method")
                    || map.contains_key("result") == map.contains_key("error")
                {
                    return;
                }
                match serde_json::from_value::<JsonRpcResponse>(value) {
                    Ok(response) => {
                        if let Some(id) = response.id
                            && let Some(tx) = self.pending.lock().await.remove(&id)
                            && tx.send(response).is_err()
                        {
                            crate::logging::debug("MCP response receiver already closed");
                        }
                    }
                    Err(err) => crate::logging::debug(&format!(
                        "MCP [{}]: unparseable response: {err}",
                        self.name
                    )),
                }
            }
            _ => {}
        }
    }

    /// Fail an in-flight request with a transport error so its caller returns
    /// immediately instead of waiting out the request timeout.
    async fn fail(&self, id: Option<u64>, message: String) {
        crate::logging::warn(&format!("MCP [{}]: {message}", self.name));
        let Some(id) = id else { return };
        if let Some(tx) = self.pending.lock().await.remove(&id)
            && tx
                .send(JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: Some(id),
                    result: None,
                    error: Some(JsonRpcError {
                        code: TRANSPORT_ERROR_CODE,
                        message,
                        data: None,
                    }),
                })
                .is_err()
        {
            // Requests may have timed out or been cancelled during shutdown.
            crate::logging::debug("MCP error response receiver already closed");
        }
    }

    fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.stop.notify_one();
    }

    async fn close(&self, message: &str) {
        self.mark_closed();
        let pending = std::mem::take(&mut *self.pending.lock().await);
        for (id, tx) in pending {
            if tx
                .send(JsonRpcResponse {
                    jsonrpc: "2.0".to_string(),
                    id: Some(id),
                    result: None,
                    error: Some(JsonRpcError {
                        code: TRANSPORT_ERROR_CODE,
                        message: message.to_string(),
                        data: None,
                    }),
                })
                .is_err()
            {
                // Requests may have timed out or been cancelled during shutdown.
                crate::logging::debug("MCP error response receiver already closed");
            }
        }
    }

    fn bearer_token(&self) -> Option<String> {
        self.bearer
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// Metadata about an outbound message needed for routing errors.
struct Outbound {
    id: Option<u64>,
    method: Option<String>,
}

fn outbound_info(body: &str) -> Outbound {
    let value: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    Outbound {
        id: value.get("id").and_then(Value::as_u64),
        method: value
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

async fn read_body(
    response: reqwest::Response,
    limit: usize,
) -> std::result::Result<String, String> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(format!("MCP HTTP response exceeds {limit} byte limit"));
    }
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk =
            chunk.map_err(|err| format!("MCP response read failed: {}", err.without_url()))?;
        if body.len().saturating_add(chunk.len()) > limit {
            return Err(format!("MCP HTTP response exceeds {limit} byte limit"));
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| "MCP HTTP response is not UTF-8".to_string())
}

fn snippet(text: &str) -> String {
    let trimmed = text.trim();
    let mut out: String = trimmed.chars().take(300).collect();
    if trimmed.chars().count() > 300 {
        out.push('…');
    }
    out
}

async fn send_post(
    state: &RemoteState,
    url: reqwest::Url,
    body: &str,
) -> reqwest::Result<reqwest::Response> {
    state
        .request(reqwest::Method::POST, url)
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json, text/event-stream")
        .body(body.to_string())
        .send()
        .await
}

mod connection;
mod post;
mod sse;
pub(super) use connection::{RemoteConnection, start};
#[cfg(test)]
use sse::{SseEvent, SseParser, validate_endpoint};

#[cfg(test)]
#[path = "remote_tests.rs"]
mod remote_tests;
