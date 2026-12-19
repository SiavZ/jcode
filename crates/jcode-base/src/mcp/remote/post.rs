// Purpose: Schedule bounded HTTP requests and process Streamable HTTP JSON or event-stream replies.
// Invariants: Stop cancelled requests, honor per-request timeouts and fail an expired session without replaying the tool call.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/remote/post.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/mcp/remote/sse.rs
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/remote/post.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// └── crates/jcode-base/src/mcp/remote/connection.rs
use super::*;

use super::sse::{SseParser, sse_post_inner};
// ---------------------------------------------------------------------------
// Streamable HTTP
// ---------------------------------------------------------------------------

pub(super) async fn outbound_worker(
    state: Arc<RemoteState>,
    mut writer_rx: mpsc::Receiver<String>,
    legacy: bool,
) {
    let mut requests = JoinSet::new();
    loop {
        if state.closed.load(Ordering::SeqCst) {
            break;
        }
        tokio::select! {
            biased;
            _ = state.stop.notified() => break,
            _ = requests.join_next(), if !requests.is_empty() => {},
            body = writer_rx.recv(), if requests.len() < MAX_CONCURRENT_REQUESTS => {
                let Some(body) = body else { break };
                let info = outbound_info(&body);
                if info.id.is_none() {
                    // An initialized notification must finish posting before
                    // tools/list starts, but cannot block shutdown.
                    tokio::select! {
                        _ = state.stop.notified() => break,
                        _ = post_message(Arc::clone(&state), body, info, legacy) => {},
                    }
                } else {
                    requests.spawn(post_message(Arc::clone(&state), body, info, legacy));
                }
            }
        }
    }
    requests.shutdown().await;
    state.close("MCP transport closed").await;
}

async fn post_message(state: Arc<RemoteState>, body: String, info: Outbound, legacy: bool) {
    // Skip queued requests whose caller has already timed out or cancelled.
    if let Some(id) = info.id
        && !state.pending.lock().await.contains_key(&id)
    {
        return;
    }
    let post = async {
        if legacy {
            sse_post_inner(&state, &body, &info).await
        } else {
            streamable_post_inner(&state, &body, &info).await
        }
    };
    let cancelled = async {
        let Some(id) = info.id else {
            std::future::pending::<()>().await;
            return;
        };
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if !state.pending.lock().await.contains_key(&id) {
                break;
            }
        }
    };
    let result = tokio::select! {
        _ = cancelled => return,
        result = tokio::time::timeout(state.request_timeout, post) =>
            result.unwrap_or_else(|_| Err("MCP HTTP request timed out".to_string())),
    };
    if let Err(message) = result {
        if info.id.is_none() {
            state.close(&message).await;
        } else {
            state.fail(info.id, message).await;
        }
    }
}

async fn streamable_post_inner(
    state: &Arc<RemoteState>,
    body: &str,
    info: &Outbound,
) -> std::result::Result<(), String> {
    let is_initialize = info.method.as_deref() == Some("initialize");
    let send = |state: &Arc<RemoteState>| {
        let url = state.url.clone();
        let body = body.to_string();
        let state = Arc::clone(state);
        async move { send_post(&state, url, &body).await }
    };

    let failed = state.bearer_token();
    let mut response = send(state).await.map_err(|err| {
        format!(
            "HTTP request to MCP server '{}' failed: {}",
            state.name,
            err.without_url()
        )
    })?;
    if response.status() == StatusCode::UNAUTHORIZED
        && state.recover_from_unauthorized(failed).await
    {
        response = send(state).await.map_err(|err| {
            format!(
                "HTTP request to MCP server '{}' failed: {}",
                state.name,
                err.without_url()
            )
        })?;
    }

    let status = response.status();
    if status == StatusCode::UNAUTHORIZED {
        return Err(state.unauthorized_message());
    }
    if status == StatusCode::NOT_FOUND
        && state
            .session_id
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    {
        // The server dropped our session. Mark the connection dead so the next
        // tool call reconnects with a fresh `initialize`.
        let message = format!(
            "MCP server '{}' session expired; reconnect to start a new session",
            state.name
        );
        state.close(&message).await;
        return Err(message);
    }
    if !status.is_success() {
        if is_initialize
            && matches!(
                status,
                StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            )
        {
            state.fallback_to_sse.store(true, Ordering::SeqCst);
        }
        let text = read_body(response, MAX_ERROR_BYTES)
            .await
            .map_err(|error| format!("MCP HTTP {status} error body could not be read: {error}"))?;
        return Err(format!(
            "MCP server '{}' returned HTTP {}: {}",
            state.name,
            status,
            snippet(&text)
        ));
    }

    if is_initialize
        && let Some(session) = response
            .headers()
            .get(SESSION_HEADER)
            .map(|value| value.to_str())
            .transpose()
            .map_err(|_| "MCP server returned a non-text session ID".to_string())?
    {
        if session.is_empty() || !session.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
            return Err("MCP server returned an invalid session ID".to_string());
        }
        *state.session_id.write().unwrap_or_else(|p| p.into_inner()) = Some(session.to_string());
    }

    if info.id.is_none() {
        return Ok(());
    }
    if status == StatusCode::ACCEPTED || status == StatusCode::NO_CONTENT {
        return Err("MCP server accepted a request without a JSON-RPC response".to_string());
    }

    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .map(|value| value.to_str())
        .transpose()
        .map_err(|_| "MCP response Content-Type is not valid text".to_string())?
        .unwrap_or("")
        .to_ascii_lowercase();

    if content_type.starts_with("text/event-stream") {
        let mut stream = response.bytes_stream();
        let mut parser = SseParser::default();
        let mut received = 0usize;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|err| {
                format!("MCP server '{}' response stream failed: {err}", state.name)
            })?;
            received = received.saturating_add(chunk.len());
            if received > MAX_RESPONSE_BYTES {
                return Err("MCP SSE response exceeds size limit".to_string());
            }
            for event in parser.push(&chunk).map_err(|err| err.to_string())? {
                if event
                    .event
                    .as_deref()
                    .is_none_or(|kind| kind.is_empty() || kind == "message")
                {
                    let value = serde_json::from_str::<Value>(&event.data)
                        .map_err(|err| format!("MCP SSE returned invalid JSON: {err}"))?;
                    state.dispatch(value).await;
                }
            }
            if let Some(id) = info.id
                && !state.pending.lock().await.contains_key(&id)
            {
                // Our response arrived; stop reading so the server can close.
                return Ok(());
            }
        }
        if let Some(id) = info.id
            && state.pending.lock().await.contains_key(&id)
        {
            return Err(format!(
                "MCP server '{}' closed the response stream without answering",
                state.name
            ));
        }
        return Ok(());
    }

    if content_type.split(';').next().map(str::trim) != Some("application/json") {
        return Err(format!(
            "MCP server returned unsupported Content-Type: {content_type}"
        ));
    }
    let text = read_body(response, MAX_RESPONSE_BYTES).await?;
    if text.trim().is_empty() {
        return Err(format!(
            "MCP server '{}' returned an empty response",
            state.name
        ));
    }
    let value: Value = serde_json::from_str(&text).map_err(|err| {
        format!(
            "MCP server '{}' returned invalid JSON ({err}): {}",
            state.name,
            snippet(&text)
        )
    })?;
    state.dispatch(value).await;
    if let Some(id) = info.id
        && state.pending.lock().await.contains_key(&id)
    {
        return Err("MCP server returned no matching JSON-RPC response".to_string());
    }
    Ok(())
}
