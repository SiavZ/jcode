// Purpose: Parse fragmented event streams and route legacy endpoint announcements, replies and POSTs.
// Invariants: Enforce same-origin endpoints and limit chunks, lines and events while tolerating split UTF-8 and line terminators.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/remote/sse.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/remote/sse.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// ├── crates/jcode-base/src/mcp/remote/connection.rs
// ├── crates/jcode-base/src/mcp/remote/parsing_tests.rs
// └── crates/jcode-base/src/mcp/remote/post.rs
use super::*;

// ---------------------------------------------------------------------------
// Legacy HTTP+SSE
// ---------------------------------------------------------------------------

pub(super) async fn open_sse_stream(state: &Arc<RemoteState>) -> Result<reqwest::Response> {
    let get = |state: &Arc<RemoteState>| {
        state
            .request(reqwest::Method::GET, state.url.clone())
            .header(ACCEPT, "text/event-stream")
            .send()
    };
    let failed = state.bearer_token();
    let mut response = get(state)
        .await
        .map_err(reqwest::Error::without_url)
        .context("SSE connect failed")?;
    if response.status() == StatusCode::UNAUTHORIZED
        && state.recover_from_unauthorized(failed).await
    {
        response = get(state)
            .await
            .map_err(reqwest::Error::without_url)
            .context("SSE connect failed")?;
    }
    let status = response.status();
    if status == StatusCode::UNAUTHORIZED {
        bail!(state.unauthorized_message());
    }
    if !status.is_success() {
        let text = read_body(response, MAX_ERROR_BYTES)
            .await
            .map_err(|error| {
                anyhow::anyhow!("SSE HTTP {status} error body could not be read: {error}")
            })?;
        bail!("SSE connect returned HTTP {status}: {}", snippet(&text));
    }
    if response
        .headers()
        .get(CONTENT_TYPE)
        .map(|value| value.to_str())
        .transpose()
        .context("MCP SSE Content-Type is not valid text")?
        .is_none_or(|v| {
            !v.split(';')
                .next()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("text/event-stream"))
        })
    {
        bail!("MCP legacy GET did not return text/event-stream");
    }
    Ok(response)
}

pub(super) fn validate_endpoint(base: &reqwest::Url, data: &str) -> Result<reqwest::Url> {
    let url = base.join(data.trim()).context("invalid SSE endpoint URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.origin() != base.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        bail!(
            "MCP SSE endpoint must have the same origin as the configured URL and no userinfo or fragment"
        );
    }
    Ok(url)
}

pub(super) async fn sse_reader(
    state: Arc<RemoteState>,
    response: reqwest::Response,
    endpoint_tx: oneshot::Sender<Result<reqwest::Url>>,
) {
    let mut endpoint_tx = Some(endpoint_tx);
    let mut stream = response.bytes_stream();
    let mut parser = SseParser::default();
    let result: Result<()> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(reqwest::Error::without_url)?;
            for event in parser.push(&chunk)? {
                if event.event.as_deref() == Some("endpoint") {
                    if let Some(tx) = endpoint_tx.take() {
                        let endpoint = validate_endpoint(&state.url, &event.data);
                        let valid = endpoint.is_ok();
                        if tx.send(endpoint).is_err() {
                            crate::logging::debug("MCP SSE endpoint receiver already closed");
                        }
                        if !valid {
                            bail!("invalid MCP SSE endpoint");
                        }
                    }
                    continue;
                }
                if endpoint_tx.is_some() {
                    // The legacy transport requires its endpoint announcement
                    // before any JSON-RPC messages.
                    bail!("MCP SSE first event was not an endpoint");
                }
                if event
                    .event
                    .as_deref()
                    .is_none_or(|kind| kind.is_empty() || kind == "message")
                {
                    let value = serde_json::from_str::<Value>(&event.data)
                        .context("MCP SSE message contains invalid JSON")?;
                    state.dispatch(value).await;
                }
            }
        }
        Ok(())
    }
    .await;
    if let Some(tx) = endpoint_tx
        && tx
            .send(Err(anyhow::anyhow!(
                "MCP SSE stream ended before announcing an endpoint"
            )))
            .is_err()
    {
        crate::logging::debug("MCP SSE endpoint receiver closed before stream ended");
    }
    let message = match result {
        Ok(()) => "MCP SSE stream closed".to_string(),
        Err(err) => format!("MCP SSE stream failed: {err:#}"),
    };
    state.close(&message).await;
}

pub(super) async fn sse_post_inner(
    state: &Arc<RemoteState>,
    body: &str,
    _info: &Outbound,
) -> std::result::Result<(), String> {
    if state.closed.load(Ordering::SeqCst) {
        return Err("MCP SSE connection is closed".to_string());
    }
    let endpoint = state
        .post_endpoint
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
        .ok_or_else(|| "MCP SSE connection has no endpoint".to_string())?;
    let failed = state.bearer_token();
    let mut response = send_post(state, endpoint.clone(), body)
        .await
        .map_err(|err| format!("MCP HTTP request failed: {}", err.without_url()))?;
    if response.status() == StatusCode::UNAUTHORIZED
        && state.recover_from_unauthorized(failed).await
    {
        response = send_post(state, endpoint, body)
            .await
            .map_err(|err| format!("MCP HTTP request failed: {}", err.without_url()))?;
    }
    if response.status() == StatusCode::UNAUTHORIZED {
        return Err(state.unauthorized_message());
    }
    if !response.status().is_success() {
        let status = response.status();
        let text = read_body(response, MAX_ERROR_BYTES)
            .await
            .map_err(|error| format!("MCP HTTP {status} error body could not be read: {error}"))?;
        return Err(format!(
            "MCP server '{}' returned HTTP {status}: {}",
            state.name,
            snippet(&text)
        ));
    }
    Ok(()) // JSON-RPC replies arrive exclusively on the legacy SSE stream.
}

// ---------------------------------------------------------------------------
// SSE parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::mcp) struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental UTF-8 SSE parser supporting LF, CRLF and bare CR, a leading
/// BOM, comments, empty fields and multiline data. Bounds apply to each event
/// and line, not the lifetime of an indefinitely running legacy stream.
#[derive(Default)]
pub(in crate::mcp) struct SseParser {
    line: Vec<u8>,
    event: Option<String>,
    data: String,
    has_data: bool,
    event_bytes: usize,
    skip_lf: bool,
    first_line: bool,
}

impl SseParser {
    pub(in crate::mcp) fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>> {
        if chunk.len() > MAX_RESPONSE_BYTES {
            bail!("MCP SSE chunk exceeds {MAX_RESPONSE_BYTES} bytes");
        }
        let mut events = Vec::new();
        for &byte in chunk {
            if self.skip_lf {
                self.skip_lf = false;
                if byte == b'\n' {
                    continue;
                }
            }
            if byte == b'\n' || byte == b'\r' {
                self.skip_lf = byte == b'\r';
                if let Some(event) = self.finish_line()? {
                    if events.len() >= 4096 {
                        bail!("too many MCP SSE events in one chunk");
                    }
                    events.push(event);
                }
            } else {
                if self.line.len() >= MAX_RESPONSE_BYTES {
                    bail!("MCP SSE line exceeds {MAX_RESPONSE_BYTES} bytes");
                }
                self.line.push(byte);
            }
        }
        Ok(events)
    }

    fn finish_line(&mut self) -> Result<Option<SseEvent>> {
        let bytes = std::mem::take(&mut self.line);
        let mut line = String::from_utf8(bytes).context("MCP SSE is not UTF-8")?;
        if !self.first_line {
            self.first_line = true;
            if let Some(rest) = line.strip_prefix('\u{feff}') {
                line = rest.to_string();
            }
        }
        if line.is_empty() {
            self.event_bytes = 0;
            let event = self.event.take();
            if self.has_data {
                self.has_data = false;
                self.data.pop(); // Remove only the last data-line newline.
                return Ok(Some(SseEvent {
                    event,
                    data: std::mem::take(&mut self.data),
                }));
            }
            return Ok(None);
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line.as_str(), ""),
        };
        if matches!(field, "event" | "data") {
            self.event_bytes = self.event_bytes.saturating_add(value.len() + 1);
            if self.event_bytes > MAX_RESPONSE_BYTES {
                bail!("MCP SSE event exceeds {MAX_RESPONSE_BYTES} bytes");
            }
        }
        match field {
            "event" => self.event = Some(value.to_string()),
            "data" => {
                self.has_data = true;
                self.data.push_str(value);
                self.data.push('\n');
            }
            _ => {}
        }
        Ok(None)
    }
}
