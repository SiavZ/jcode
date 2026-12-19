// Purpose: Validate headers and open Streamable HTTP or legacy SSE workers for one client.
// Invariants: Disable redirects, bound endpoint negotiation and cancel owned workers and waiters on shutdown or drop.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/remote/connection.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/mcp/remote/post.rs
// ├── crates/jcode-base/src/mcp/remote/sse.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/remote/connection.rs
// ├── crates/jcode-base/src/mcp/client.rs
// └── crates/jcode-base/src/mcp/remote.rs
use super::*;

use super::{
    post::outbound_worker,
    sse::{open_sse_stream, sse_reader},
};
/// A live remote connection. Dropping it stops its background tasks.
pub(in crate::mcp) struct RemoteConnection {
    state: Arc<RemoteState>,
    tasks: Vec<JoinHandle<()>>,
}

impl RemoteConnection {
    pub(in crate::mcp) fn is_running(&self) -> bool {
        !self.state.closed.load(Ordering::SeqCst)
    }

    pub(in crate::mcp) fn is_legacy(&self) -> bool {
        self.state
            .post_endpoint
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }

    pub(in crate::mcp) fn wants_sse_fallback(&self) -> bool {
        self.state.fallback_to_sse.load(Ordering::SeqCst)
    }

    pub(in crate::mcp) fn set_protocol_version(&self, version: &str) {
        *self
            .state
            .protocol_version
            .write()
            .unwrap_or_else(|p| p.into_inner()) = Some(version.to_string());
    }

    /// Terminate the session (best effort) and stop background tasks.
    pub(in crate::mcp) async fn shutdown(&mut self) {
        // Stop and reap workers first. Their JoinSets own every HTTP request,
        // including requests blocked while receiving an unbounded SSE stream.
        self.state.close("MCP connection shut down").await;
        for task in &self.tasks {
            task.abort();
        }
        for task in self.tasks.drain(..) {
            if let Err(error) = task.await
                && !error.is_cancelled()
            {
                crate::logging::warn(&format!("MCP worker failed during shutdown: {error}"));
            }
        }
        let session = self
            .state
            .session_id
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if session.is_some() {
            let request = self
                .state
                .request(reqwest::Method::DELETE, self.state.url.clone());
            match tokio::time::timeout(Duration::from_secs(2), request.send()).await {
                Ok(Ok(response))
                    if response.status().is_success()
                        || response.status() == StatusCode::NOT_FOUND => {}
                Ok(Ok(response)) => crate::logging::debug(&format!(
                    "MCP session termination returned HTTP {}",
                    response.status()
                )),
                Ok(Err(error)) => crate::logging::debug(&format!(
                    "MCP session termination failed: {}",
                    error.without_url()
                )),
                Err(_) => crate::logging::debug("MCP session termination timed out"),
            }
        }
    }
}

impl Drop for RemoteConnection {
    fn drop(&mut self) {
        self.state.mark_closed();
        for task in &self.tasks {
            task.abort();
        }
        // Handles may outlive their owner. Wake them instead of waiting for
        // their configured timeout after the connection has been dropped.
        if let Ok(mut pending) = self.state.pending.try_lock() {
            pending.clear();
        } else if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let pending = Arc::clone(&self.state.pending);
            runtime.spawn(async move { pending.lock().await.clear() });
        }
    }
}

fn build_static_headers(config: &McpServerConfig) -> Result<(HeaderMap, bool)> {
    let mut headers = HeaderMap::new();
    let mut has_auth = false;
    for (key, value) in &config.headers {
        let name = HeaderName::from_bytes(key.trim().as_bytes())
            .with_context(|| format!("invalid header name '{key}'"))?;
        if matches!(
            name.as_str(),
            "host" | "content-length" | "transfer-encoding" | SESSION_HEADER | PROTOCOL_HEADER
        ) {
            bail!("header '{key}' is controlled by the MCP transport");
        }
        if name == AUTHORIZATION {
            has_auth = true;
        }
        let value = HeaderValue::from_str(value.trim())
            .with_context(|| format!("invalid value for header '{key}'"))?;
        headers.insert(name, value);
    }
    Ok((headers, has_auth))
}

/// Start a remote transport. The caller still has to run the MCP
/// `initialize` handshake over the returned handle channels.
pub(in crate::mcp) async fn start(
    name: &str,
    config: &McpServerConfig,
    transport: RemoteTransport,
    writer_rx: mpsc::Receiver<String>,
    pending: Pending,
    closed: Arc<AtomicBool>,
) -> Result<RemoteConnection> {
    let raw_url = config
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .with_context(|| format!("MCP server '{name}' has no url"))?;
    let url =
        reqwest::Url::parse(raw_url).with_context(|| format!("invalid MCP url '{raw_url}'"))?;
    if !matches!(url.scheme(), "http" | "https") {
        bail!("MCP url must be http(s): {raw_url}");
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        bail!("MCP URL must not contain userinfo or a fragment");
    }
    let (static_headers, static_auth) = build_static_headers(config)?;
    let bearer = if static_auth {
        None
    } else {
        oauth::access_token_for(oauth::Target::server(name, url.as_str()))
            .await
            .unwrap_or_else(|err| {
                crate::logging::warn(&format!(
                    "MCP [{name}]: could not load stored OAuth token: {err:#}"
                ));
                None
            })
    };

    let state = Arc::new(RemoteState {
        name: name.to_string(),
        url,
        static_headers,
        static_auth,
        bearer: std::sync::RwLock::new(bearer),
        session_id: std::sync::RwLock::new(None),
        protocol_version: std::sync::RwLock::new(None),
        post_endpoint: std::sync::RwLock::new(None),
        pending,
        closed,
        stop: Notify::new(),
        request_timeout: crate::mcp::protocol::request_timeout_for(config),
        fallback_to_sse: AtomicBool::new(false),
        // Even custom headers (not just Authorization) can contain credentials.
        // Never follow a redirect with them to a server-selected destination.
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .context("build MCP HTTP client")?,
    });

    // Construct the RAII owner before any fallible setup, so a timeout or
    // cancellation while waiting for a legacy endpoint cannot leak its reader.
    let mut connection = RemoteConnection {
        state: Arc::clone(&state),
        tasks: Vec::new(),
    };
    match transport {
        RemoteTransport::StreamableHttp => {
            connection.tasks.push(tokio::spawn(outbound_worker(
                Arc::clone(&state),
                writer_rx,
                false,
            )));
        }
        RemoteTransport::LegacySse => {
            let (endpoint_tx, endpoint_rx) = oneshot::channel();
            let response = tokio::time::timeout(state.request_timeout, open_sse_stream(&state))
                .await
                .context("SSE connection timed out")??;
            connection.tasks.push(tokio::spawn(sse_reader(
                Arc::clone(&state),
                response,
                endpoint_tx,
            )));
            let endpoint =
                tokio::time::timeout(SSE_ENDPOINT_TIMEOUT.min(state.request_timeout), endpoint_rx)
                    .await
                    .with_context(|| {
                        format!("MCP server '{name}' did not announce an SSE endpoint")
                    })?
                    .with_context(|| format!("MCP server '{name}' closed the SSE stream"))??;
            *state
                .post_endpoint
                .write()
                .unwrap_or_else(|p| p.into_inner()) = Some(endpoint);
            connection.tasks.push(tokio::spawn(outbound_worker(
                Arc::clone(&state),
                writer_rx,
                true,
            )));
        }
    }

    Ok(connection)
}
