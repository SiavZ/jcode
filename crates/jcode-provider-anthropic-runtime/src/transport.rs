// Purpose: Send authenticated Messages requests, tag usage resets and decode timed stream chunks.
// Invariants: Preserve retry timing, incomplete UTF-8 bytes and terminal usage across transport errors.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/transport.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/error_classification.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic-runtime/src/sse_event_processing.rs
// ├── crates/jcode-provider-anthropic-runtime/src/tenant.rs
// ├── crates/jcode-provider-anthropic-runtime/src/usage_recording.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/transport.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/quota.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/sse_utf8_chunk_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/transport_retry_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/usage_limit_reset_tests.rs
// └── crates/jcode-provider-anthropic-runtime/src/usage_recording.rs
use super::*;
use jcode_provider_core::request_compression::CompressionMode;

#[derive(Debug)]
pub(super) struct AnthropicSendFailure;

impl std::fmt::Display for AnthropicSendFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Failed to send request to Anthropic API")
    }
}

pub(super) fn needs_http1_retry(error: &anyhow::Error) -> bool {
    error.is::<AnthropicSendFailure>()
        && format!("{error:#}").contains("http2 error: keep-alive timed out")
}

// A stalled upload is better evidence for this request than the shared uplink
// estimate. Always still enforces the endpoint and minimum-size checks.
pub(super) fn attempt_compression(mode: CompressionMode, retry_http1: bool) -> CompressionMode {
    match (mode, retry_http1) {
        (CompressionMode::Auto, true) => CompressionMode::Always,
        _ => mode,
    }
}

/// API version header
const API_VERSION: &str = "2023-06-01";

/// A subscription usage limit that resets later than this cannot clear during
/// this turn's retries (about two minutes of capped Retry-After sleeps).
const USAGE_LIMIT_FAIL_FAST_AFTER: std::time::Duration = std::time::Duration::from_secs(120);

/// Marks a 429 whose subscription usage limit resets well beyond what the
/// retry loop can wait. Retrying on the same credential is doomed.
#[derive(Debug)]
pub(super) struct UsageLimitExhausted {
    message: String,
}

impl std::fmt::Display for UsageLimitExhausted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UsageLimitExhausted {}

/// Seconds until a rejected unified (subscription) limit resets, from the
/// `anthropic-ratelimit-unified-*` headers. `None` when the headers do not
/// describe a rejected limit.
fn unified_limit_reset_in(headers: &HeaderMap, now_secs: i64) -> Option<u64> {
    let header = |name: &str| {
        let Ok(value) = headers.get(name)?.to_str() else {
            return None;
        };
        Some(value.trim())
    };
    if header("anthropic-ratelimit-unified-status") != Some("rejected") {
        return None;
    }
    let Ok(reset) = header("anthropic-ratelimit-unified-reset")?.parse::<i64>() else {
        return None;
    };
    Some(reset.saturating_sub(now_secs).max(0) as u64)
}

/// Build the error for a failed Messages response. A 429 whose usage limit
/// resets far in the future is tagged so the retry loop fails fast, with the
/// reset time in the message.
pub(super) fn anthropic_status_error(
    status: reqwest::StatusCode,
    headers: &HeaderMap,
    error_text: &str,
) -> anyhow::Error {
    let message = format!("Anthropic API error ({}): {}", status, error_text);
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let reset_in = unified_limit_reset_in(headers, chrono::Utc::now().timestamp());
        let usage_limit_body = error_text.to_ascii_lowercase().contains("usage limit");
        let far = match reset_in {
            Some(secs) => std::time::Duration::from_secs(secs) > USAGE_LIMIT_FAIL_FAST_AFTER,
            None => usage_limit_body,
        };
        if far {
            let now = chrono::Utc::now();
            let detail = match reset_in {
                Some(secs) => {
                    let at = now + chrono::Duration::seconds(secs as i64);
                    format!(
                        " Usage limit reached for this Claude account; resets in {} ({} UTC).",
                        format_reset_duration(secs),
                        at.format("%Y-%m-%d %H:%M")
                    )
                }
                None => " Usage limit reached for this Claude account.".to_string(),
            };
            // Stable marker so same-provider account failover can detect the
            // exhaustion without matching the wording above.
            let marker = jcode_provider_core::account_usage_limit_marker(
                reset_in.map(|secs| now.timestamp() + secs as i64),
            );
            return anyhow::Error::new(UsageLimitExhausted {
                message: format!("{message}{detail} {marker}"),
            });
        }
    }
    jcode_provider_core::retry_after::error_with_retry_after(
        message,
        jcode_provider_core::retry_after::retry_after(headers)
            .or_else(|| jcode_provider_core::retry_after::retry_after_body(error_text)),
    )
}

/// Attach the reset time to a far usage-limit error in machine-readable form,
/// so a server-initiated turn can schedule its resume at the reset and
/// clients receive `retry_after_secs`. Other errors pass through unchanged.
pub(super) fn tag_usage_limit_reset(error: anyhow::Error, headers: &HeaderMap) -> anyhow::Error {
    if error.downcast_ref::<UsageLimitExhausted>().is_none() {
        return error;
    }
    let reset_in = unified_limit_reset_in(headers, chrono::Utc::now().timestamp())
        .map(std::time::Duration::from_secs);
    jcode_provider_core::usage_limit_resume::with_usage_limit_reset(error, reset_in)
}

/// Sleep before a retry, but wake early when the stored Claude credential
/// changes (a swap announced through the process-wide credential signal).
/// Returns the new token when one is now stored, so the retry uses it.
pub(super) async fn sleep_until_retry_or_credential_swap(
    delay: std::time::Duration,
    mut generation: u64,
    is_oauth: bool,
    current_token: &str,
    credentials: &Arc<RwLock<Option<CachedCredentials>>>,
    account_pin: &AccountPinSlot,
) -> Option<String> {
    if !is_oauth {
        tokio::time::sleep(delay).await;
        return None;
    }
    let deadline = tokio::time::Instant::now() + delay;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => return None,
            _ = auth::credential_signal::changed_since(generation) => {
                generation = auth::credential_signal::generation();
                // Unrelated auth changes also bump the signal. Only cut the
                // wait short when the Claude credential really changed.
                if let Ok((token, true)) =
                    resolve_oauth_access_token(credentials, account_pin).await
                    && token != current_token
                {
                    jcode_base::logging::info(
                        "Claude credentials changed during retry wait; retrying now with the new account",
                    );
                    return Some(token);
                }
            }
        }
    }
}

// Retries use a fresh unpooled client: the fault that broke attempt N
// (e.g. TLS BadRecordMac from a corrupting middlebox) may also have
// poisoned other idle pooled connections opened through the same path,
// so reusing the shared pool can fail identically. A fresh client
// guarantees a brand-new TCP+TLS connection.
pub(super) async fn attempt_client(
    client: &Client,
    attempt: u32,
    retry_http1: bool,
    tenant: bool,
    tx: &mpsc::Sender<Result<StreamEvent>>,
) -> Option<Client> {
    Some(if attempt == 0 || tenant {
        client.clone()
    } else if retry_http1 {
        match jcode_provider_core::fresh_http1_transport_client() {
            Ok(client) => client,
            Err(error) => {
                if let Err(error) = tx
                    .send(Err(anyhow::Error::new(error)
                        .context("Building Anthropic HTTP/1.1 retry client")))
                    .await
                {
                    jcode_base::logging::debug(&format!(
                        "Could not report Anthropic HTTP/1.1 retry client error: {error}"
                    ));
                }
                return None;
            }
        }
    } else {
        jcode_provider_core::fresh_transport_client()
    })
}

/// Stream the response from Anthropic API
#[expect(
    clippy::too_many_arguments,
    reason = "streaming requires transport, authentication, request, event, and session context"
)]
pub(super) async fn stream_response(
    client: Client,
    token: String,
    is_oauth: bool,
    request: &ApiRequest,
    tx: mpsc::Sender<Result<StreamEvent>>,
    model_name: &str,
    oauth_session_id: &str,
    direct_transport: &DirectTransportConfig,
    compression_mode: jcode_provider_core::request_compression::CompressionMode,
    response_accepted: &mut bool,
    usage_label: Option<&str>,
) -> Result<()> {
    use jcode_message_types::ConnectionPhase;
    let requested_model_base = strip_1m_suffix(&request.model).to_ascii_lowercase();
    if !direct_transport.tenant
        && jcode_env::var("JCODE_ANTHROPIC_DEBUG")
            .map(|v| v == "1")
            .unwrap_or(false)
        && let Ok(json) = serde_json::to_string_pretty(request)
    {
        jcode_base::logging::info(&format!("Anthropic request payload:\n{}", json));
    }

    if tx
        .send(Ok(StreamEvent::ConnectionPhase {
            phase: ConnectionPhase::SendingRequest,
        }))
        .await
        .is_err()
    {
        jcode_base::logging::debug("Anthropic phase receiver closed");
    }

    let connect_start = std::time::Instant::now();
    let stream_idle_timeout = direct_transport.stream_idle_timeout();
    // Build request with appropriate auth headers
    let url = if direct_transport.tenant {
        direct_transport.api_url.clone()
    } else if is_oauth {
        oauth_api_url()
    } else {
        direct_transport.api_url.clone()
    };
    // Local HTTP regressions exercise the real OAuth retry loop without
    // permitting a production environment override of the OAuth endpoint.
    let url = if is_oauth {
        direct_transport.oauth_api_url.clone().unwrap_or(url)
    } else {
        url
    };

    let mut req = client.post(&url);
    if !is_oauth {
        req = req.headers(
            direct_transport
                .headers
                .clone()
                .map_err(anyhow::Error::msg)?,
        );
    }
    req = req.header("anthropic-version", API_VERSION).header(
        "accept",
        if is_oauth {
            "application/json"
        } else {
            "text/event-stream"
        },
    );

    if is_oauth {
        // OAuth tokens require:
        // 1. Bearer auth (NOT x-api-key)
        // 2. User-Agent matching Claude CLI
        // 3. Multiple beta headers
        // 4. ?beta=true query param (in URL above)
        let beta_header = anthropic_beta_header_with_thinking(
            oauth_beta_headers(model_name),
            request.thinking.is_some(),
        );
        let beta_header = reasoning_request::with_binding_beta(&beta_header, &request.thinking);
        req = apply_oauth_attribution_headers(
            req.header("Authorization", format!("Bearer {}", token))
                .header("User-Agent", CLAUDE_CLI_USER_AGENT)
                .header("anthropic-beta", beta_header),
            oauth_session_id,
        );
    } else {
        // Direct API keys use x-api-key
        // Include prompt-caching beta header
        let beta_header = if is_1m_model(model_name) {
            "prompt-caching-2024-07-31,context-1m-2025-08-07"
        } else {
            "prompt-caching-2024-07-31"
        };
        let beta_header =
            anthropic_beta_header_with_thinking(beta_header, request.thinking.is_some());
        let beta_header = reasoning_request::with_binding_beta(&beta_header, &request.thinking);
        req = match direct_transport.auth_mode.as_str() {
            "none" => req,
            "bearer" => req.header("Authorization", format!("Bearer {token}")),
            "header" => {
                let header = HeaderName::from_bytes(direct_transport.auth_header.trim().as_bytes())
                    .context("invalid JCODE_ANTHROPIC_AUTH_HEADER")?;
                req.header(header, &token)
            }
            value => anyhow::bail!(
                "invalid JCODE_ANTHROPIC_AUTH value '{value}' (expected bearer, header, or none)"
            ),
        };
        req = req.header("anthropic-beta", beta_header);
    }

    let req =
        jcode_provider_core::request_compression::json_body(req, &url, request, compression_mode)?;
    let response = jcode_provider_core::transport::send_with_initial_response_timeout(
        req,
        stream_idle_timeout,
    )
    .await
    .context(AnthropicSendFailure)?;

    let connect_ms = connect_start.elapsed().as_millis();
    jcode_base::logging::info(&format!(
        "HTTP connection established in {}ms (status={})",
        connect_ms,
        response.status()
    ));

    if !direct_transport.tenant {
        usage_recording::response_limits(is_oauth, &token, usage_label, &response);
    }
    if !response.status().is_success() {
        let status = response.status();
        let headers = response.headers().clone();
        let error_text = jcode_base::util::http_error_body(response, "HTTP error").await;
        let error = anthropic_status_error(status, &headers, &error_text);
        return Err(tag_usage_limit_reset(error, &headers));
    }

    *response_accepted = true;

    if tx
        .send(Ok(StreamEvent::ConnectionPhase {
            phase: ConnectionPhase::WaitingForResponse,
        }))
        .await
        .is_err()
    {
        jcode_base::logging::debug("Anthropic phase receiver closed");
    }

    // Parse SSE stream
    let mut stream = response.bytes_stream();
    let mut buffer = String::new();
    let mut utf8 = jcode_base::util::Utf8StreamDecoder::new();
    let mut sse_state = SseStreamState {
        requested_model_base,
        ..SseStreamState::default()
    };

    // Idle timeout between streamed chunks. Configurable via
    // `[provider] stream_idle_timeout_secs` / `JCODE_STREAM_IDLE_TIMEOUT_SECS`
    // so slow reasoning models don't trip a premature timeout (issue #434).
    loop {
        let chunk = match tokio::time::timeout(stream_idle_timeout, stream.next()).await {
            Ok(Some(chunk_result)) => chunk_result.context("Error reading stream chunk")?,
            Ok(None) => break, // stream ended normally
            Err(_) => {
                jcode_base::logging::warn(&format!(
                    "Anthropic SSE stream timed out (no data for {}s)",
                    stream_idle_timeout.as_secs()
                ));
                anyhow::bail!(
                    "Stream read timeout: no data received for {} seconds",
                    stream_idle_timeout.as_secs()
                );
            }
        };
        buffer.push_str(&utf8.decode(&chunk));

        // Process complete SSE events
        while let Some(event) = parse_sse_event(&mut buffer) {
            let events = process_sse_event(&event, &mut sse_state, is_oauth);
            if event.event_type == "message_stop" {
                if !direct_transport.tenant
                    && (is_oauth || direct_transport.auth_mode != "none")
                    && let Some(receipt) =
                        usage_recording::record(is_oauth, usage_label, &request.model, &sse_state)
                            .await
                    && tx.send(Ok(receipt)).await.is_err()
                {
                    return Ok(());
                }
                usage_recording::send_final_usage(&tx, &sse_state).await;
                return Ok(());
            }
            for stream_event in events {
                if let StreamEvent::Error { ref message, .. } = stream_event
                    && is_retryable_error(&message.to_lowercase())
                {
                    anyhow::bail!("Retryable stream error: {}", message);
                }
                let failed = matches!(stream_event, StreamEvent::Error { .. });
                if tx.send(Ok(stream_event)).await.is_err() || failed {
                    return Ok(());
                }
            }
        }
    }

    usage_recording::send_final_usage(&tx, &sse_state).await;
    Ok(())
}

fn anthropic_beta_header_with_thinking(base: &str, thinking_enabled: bool) -> String {
    if thinking_enabled && !base.contains("interleaved-thinking-2025-05-14") {
        format!("{base},interleaved-thinking-2025-05-14")
    } else {
        base.to_string()
    }
}

/// Parse a single SSE event from the buffer
pub(super) fn parse_sse_event(buffer: &mut String) -> Option<SseEvent> {
    // Look for complete event (ends with double newline)
    let event_end = buffer.find("\n\n")?;
    let event_str = buffer[..event_end].to_string();
    buffer.drain(..event_end + 2);

    let mut event_type = String::new();
    let mut data = String::new();

    for line in event_str.lines() {
        if let Some(rest) = line.strip_prefix("event: ") {
            event_type = rest.to_string();
        } else if let Some(rest) = jcode_base::util::sse_data_line(line) {
            data = rest.to_string();
        }
    }

    if event_type.is_empty() && data.is_empty() {
        return None;
    }

    Some(SseEvent { event_type, data })
}
