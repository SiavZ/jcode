// Purpose: Open a TLS agent stream and coordinate model events, tool results and terminal status.
// Invariants: Redact results before transmission, count meaningful progress separately from heartbeats and stop the writer before reporting completion.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/blobs.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/endpoint.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/exec.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/request.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/response.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// ├── external: Cursor AgentService Run over TLS and HTTP/2 [runtime]
// ├── external: anyhow [runtime]
// ├── external: h2 [runtime]
// ├── external: http [runtime]
// ├── external: serde_json [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio-rustls [runtime]
// ├── external: uuid [runtime]
// └── external: webpki-roots [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── crates/jcode-provider-cursor-runtime/src/command.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests/execution.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests/mcp.rs
// └── crates/jcode-provider-cursor-runtime/src/lib.rs
//! Native Cursor Agent transport implementing `agent.v1.AgentService/Run`.
//!
//! Cursor decommissioned the old `api2.cursor.sh/aiserver.v1.ChatService/
//! StreamUnifiedChatWithTools` endpoint for API-key / CLI tokens (it now returns
//! `resource_exhausted` "Update Required" / `actionRequired: payment`). The
//! current, working transport used by the `cursor-agent` CLI is a *paced,
//! bidirectional* Connect-over-HTTP/2 stream against
//! `agentn.global.api5.cursor.sh/agent.v1.AgentService/Run`.
//!
//! Wire format (reverse-engineered by MITM-capturing the real `cursor-agent`):
//!
//! * Connect streaming framing: each message is `[1 flag byte][4-byte BE len]
//!   [payload]`. Flag `0x01` = payload gzip-compressed, `0x02` = end-of-stream
//!   trailer (JSON, `{}` on success or `{"error":...}`).
//! * frame 0 = field 1 (`RunRequest`: prompt, model, MCP tools, catalog),
//! * subsequent context, tool-result, and key/value messages are exchanged on
//!   the same open bidirectional stream as requested by the server.
//! * The client keeps the request stream **open** while reading the response,
//!   emitting periodic `f7:''` heartbeats (~5s) and only half-closing after the
//!   server completes.
//!
//! Response text arrives as `f1.f1.f1` string chunks (assistant answer) and
//! `f1.f4.f1` chunks (reasoning). A trailing flag-`0x02` frame closes the turn.

mod blobs;
mod endpoint;
mod exec;
mod request;
mod response;
#[cfg(test)]
mod tests;

use endpoint::stream_debug;
pub(crate) use endpoint::{agent_host, cli_client_version};
pub(crate) use exec::{parse_tool_request_id, resolve_native_tool_name};
pub(crate) use request::resolve_model_id;
pub(crate) use request::routed_prompt;
use request::{build_run_frames, resolve_model_id_with_catalog};
pub(crate) use response::extract_thinking_text;
use response::{extract_answer_text, next_frame};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use tokio::sync::mpsc;
use tokio::time::Instant;
use uuid::Uuid;

use jcode_message_types::StreamEvent;

const AGENT_PATH: &str = "/agent.v1.AgentService/Run";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

// --------------------------------------------------------------------------
// TLS + HTTP/2 bidirectional client
// --------------------------------------------------------------------------

fn tls_config() -> Arc<tokio_rustls::rustls::ClientConfig> {
    let mut roots = tokio_rustls::rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let mut config = tokio_rustls::rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec()];
    Arc::new(config)
}

/// Run one Cursor agent turn and forward assistant text as [`StreamEvent`]s.
#[allow(clippy::too_many_arguments)]
pub async fn run_agent_turn(
    access_token: &str,
    prompt: &str,
    model: &str,
    fast_override: Option<bool>,
    model_catalog: &[String],
    logical_session_id: Option<&str>,
    stream_uuid: &str,
    tools: &[jcode_message_types::ToolDefinition],
    system: &str,
    tool_result_rx: &mut mpsc::Receiver<jcode_provider_core::NativeToolResult>,
    tx: mpsc::Sender<Result<StreamEvent>>,
) -> Result<()> {
    use h2::client;
    use http::{Method, Request};
    use tokio_rustls::TlsConnector;

    let host = agent_host();
    let cwd = std::env::current_dir()
        .ok()
        .and_then(|p| p.to_str().map(|s| s.to_string()))
        .unwrap_or_else(|| "/".to_string());

    let _ = tx
        .send(Ok(StreamEvent::ConnectionType {
            connection: "native http2 (agent)".to_string(),
        }))
        .await;

    // Establish TLS + HTTP/2.
    let tcp = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio::net::TcpStream::connect((host.as_str(), 443)),
    )
    .await
    .with_context(|| format!("Timed out connecting to {host}:443"))?
    .with_context(|| format!("Failed to connect to {host}:443"))?;
    tcp.set_nodelay(true).ok();
    let connector = TlsConnector::from(tls_config());
    let server_name = tokio_rustls::rustls::pki_types::ServerName::try_from(host.clone())
        .context("Invalid Cursor agent host name")?;
    let tls = tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(server_name, tcp))
        .await
        .context("Timed out during TLS handshake with Cursor agent host")?
        .context("TLS handshake with Cursor agent host failed")?;

    let (h2, connection) = tokio::time::timeout(CONNECT_TIMEOUT, client::handshake(tls))
        .await
        .context("Timed out during HTTP/2 handshake with Cursor agent host")?
        .context("HTTP/2 handshake with Cursor agent host failed")?;
    // Drive the connection in the background.
    let conn_task = tokio::spawn(async move {
        let _ = connection.await;
    });
    let mut h2 = tokio::time::timeout(CONNECT_TIMEOUT, h2.ready())
        .await
        .context("Timed out waiting for HTTP/2 connection readiness")?
        .context("HTTP/2 connection not ready")?;

    let request_id = Uuid::new_v4().to_string();
    let session_id = logical_session_id
        .map(|id| Uuid::new_v5(&Uuid::NAMESPACE_DNS, id.as_bytes()))
        .unwrap_or_else(Uuid::new_v4)
        .to_string();
    let traceparent = format!(
        "00-{}-{}-01",
        Uuid::new_v4().simple(),
        &Uuid::new_v4().simple().to_string()[..16]
    );
    let blob_encryption_key = Uuid::new_v4().simple().to_string();
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("https://{host}{AGENT_PATH}"))
        .header("authorization", format!("Bearer {access_token}"))
        .header("connect-accept-encoding", "gzip,br")
        .header("connect-content-encoding", "gzip")
        .header("connect-protocol-version", "1")
        .header("te", "trailers")
        .header("content-type", "application/connect+proto")
        .header("backend-traceparent", &traceparent)
        .header("traceparent", &traceparent)
        .header("user-agent", "connect-es/1.6.1")
        .header("x-blob-encryption-key", blob_encryption_key)
        .header("x-cursor-client-type", "cli")
        .header("x-cursor-client-version", cli_client_version())
        .header("x-ghost-mode", "true")
        .header("x-request-id", &request_id)
        .header("x-original-request-id", &request_id)
        .header("x-session-id", &session_id)
        .body(())
        .context("Failed to build Cursor agent request")?;

    let (response, send_stream) = h2
        .send_request(request, false)
        .context("Failed to send Cursor agent request headers")?;

    let _ = tx.send(Ok(StreamEvent::SessionId(session_id))).await;

    let (outbound_tx, outbound_rx) = mpsc::channel::<Vec<u8>>(32);
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();

    let prompt = routed_prompt(prompt, system, tools);
    let resolved_model = resolve_model_id_with_catalog(model, fast_override, model_catalog);
    stream_debug(format_args!(
        "model requested={model} resolved={} fast={}",
        resolved_model.id, resolved_model.fast
    ));
    let frames = build_run_frames(&prompt, &resolved_model, &cwd, tools, &request_id);
    let sender = tokio::spawn(request::send_frames(
        send_stream,
        frames,
        outbound_rx,
        stop_rx,
    ));

    // Receiver: read response body frames and forward assistant text.
    let response = match tokio::time::timeout(CONNECT_TIMEOUT, response).await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => {
            let _ = stop_tx.send(());
            sender.abort();
            conn_task.abort();
            return Err(error).context("Cursor agent request failed before response headers");
        }
        Err(_) => {
            let _ = stop_tx.send(());
            sender.abort();
            conn_task.abort();
            return Err(anyhow!(
                "Timed out waiting for Cursor agent response headers"
            ));
        }
    };
    let status = response.status();
    stream_debug(format_args!("response status={status}"));
    let mut body = response.into_body();
    let mut pending: Vec<u8> = Vec::new();
    let mut error_message: Option<String> = None;
    let mut got_text = false;
    let mut in_thinking = false;
    let mut active_tool_calls: usize = 0;
    let mut blob_store: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    let mut terminal_frame = false;
    let mut idle_finished = false;
    let mut stream_error: Option<anyhow::Error> = None;

    // Idle timeouts guard against the server holding the stream open after
    // the assistant message. The first-byte budget is longer because reasoning
    // models can think for a while before streaming. The post-text budget has
    // to tolerate mid-answer pauses (reasoning models such as Grok routinely
    // go quiet for several seconds while planning a tool call); a 4s budget
    // cut those turns off with a "timed out" error after partial output.
    let first_byte_timeout = Duration::from_secs(120);
    let idle_timeout = Duration::from_secs(30);
    let tool_exec_timeout = Duration::from_secs(300);
    // Heartbeat, KV, and acknowledgement frames are transport activity, not
    // model progress. Keep a phase deadline so a server that only emits those
    // frames cannot keep a user-facing turn alive forever.
    let mut phase_started = Instant::now();
    let mut last_meaningful = phase_started;

    'read: loop {
        let budget = if active_tool_calls > 0 {
            tool_exec_timeout.saturating_sub(last_meaningful.elapsed())
        } else if got_text {
            idle_timeout.saturating_sub(last_meaningful.elapsed())
        } else {
            first_byte_timeout.saturating_sub(phase_started.elapsed())
        };
        let next = tokio::select! {
            res = tokio::time::timeout(budget, body.data()) => {
                match res {
                    Ok(Some(Ok(chunk))) => {
                        chunk
                    }
                    Ok(Some(Err(error))) => {
                        stream_error = Some(error.into());
                        break 'read;
                    }
                    Ok(None) => {
                        if !terminal_frame {
                            stream_error = Some(anyhow!(
                                "Cursor agent stream ended before an authoritative terminal frame"
                            ));
                        }
                        break 'read;
                    }
                    Err(_) => {
                        if got_text && active_tool_calls == 0 {
                            // The answer was delivered and the server just
                            // never sent its trailer. Finish the turn with
                            // what we have instead of discarding it.
                            stream_debug(format_args!(
                                "idle after text; finishing turn without trailer"
                            ));
                            idle_finished = true;
                        } else {
                            stream_error = Some(anyhow!(
                                "Cursor agent stream timed out waiting for meaningful progress"
                            ));
                        }
                        break 'read;
                    }
                }
            }
            Some(tool_res) = tool_result_rx.recv() => {
                let (id_u32, exec_id) = parse_tool_request_id(&tool_res.request_id);
                let raw_content = if tool_res.is_error {
                    tool_res.result.error.unwrap_or_default()
                } else {
                    tool_res.result.output.unwrap_or_default()
                };
                let redacted = jcode_base::message::redact_secrets(&raw_content);
                let mcp_res_bytes = crate::wire::encode_mcp_success_result(
                    id_u32,
                    exec_id,
                    &redacted,
                    tool_res.is_error,
                );
                let agent_client_bytes = crate::wire::encode_agent_client_exec_message(&mcp_res_bytes);
                let connect_bytes = crate::wire::connect_frame(&agent_client_bytes);
                let _ = outbound_tx.send(connect_bytes).await;
                active_tool_calls = active_tool_calls.saturating_sub(1);
                phase_started = Instant::now();
                last_meaningful = phase_started;
                got_text = false;
                continue 'read;
            }
        };
        let chunk = next;
        let _ = body.flow_control().release_capacity(chunk.len());
        stream_debug(format_args!("response chunk={}", chunk.len()));
        pending.extend_from_slice(&chunk);
        loop {
            let frame = match next_frame(&pending) {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(error) => {
                    stream_error = Some(error);
                    break 'read;
                }
            };
            let (flag, payload, consumed) = frame;
            stream_debug(format_args!(
                "frame flag={flag:#04x} payload_len={}",
                payload.len()
            ));
            pending.drain(..consumed);
            if flag & 0x02 != 0 {
                // end-of-stream trailer (JSON). Detect errors, then finish.
                if let Ok(text) = std::str::from_utf8(&payload)
                    && let Ok(json) = serde_json::from_str::<serde_json::Value>(text)
                    && let Some(err) = json.get("error")
                {
                    error_message = Some(err.to_string());
                }
                terminal_frame = true;
                break 'read;
            }
            if let Some(text) = extract_answer_text(&payload) {
                if in_thinking {
                    let _ = tx.send(Ok(StreamEvent::ThinkingEnd)).await;
                    in_thinking = false;
                }
                got_text = true;
                last_meaningful = Instant::now();
                if tx.send(Ok(StreamEvent::TextDelta(text))).await.is_err() {
                    break 'read;
                }
                continue;
            }
            if let Some(thinking) = extract_thinking_text(&payload) {
                if !in_thinking {
                    let _ = tx.send(Ok(StreamEvent::ThinkingStart)).await;
                    in_thinking = true;
                }
                last_meaningful = Instant::now();
                if tx
                    .send(Ok(StreamEvent::ThinkingDelta(thinking)))
                    .await
                    .is_err()
                {
                    break 'read;
                }
                continue;
            }
            if let Some(used_tokens) = crate::wire::extract_checkpoint_used_tokens(&payload) {
                last_meaningful = Instant::now();
                let _ = tx
                    .send(Ok(StreamEvent::TokenUsage {
                        input_tokens: Some(used_tokens),
                        output_tokens: Some(0),
                        cache_read_input_tokens: None,
                        cache_creation_input_tokens: None,
                    }))
                    .await;
                continue;
            }
            // KV server messages are emitted throughout a turn, including
            // ordinary chat. They must be acknowledged or Cursor keeps the
            // bidirectional stream alive indefinitely.
            let mut kv_server_data: Option<&[u8]> = None;
            for f in crate::wire::iter_fields(&payload) {
                if f.field == 4 && f.wire == 2 {
                    kv_server_data = Some(f.data);
                    break;
                }
            }
            if let Some(data) = kv_server_data {
                blobs::handle_blob(data, &mut blob_store, &outbound_tx).await;
                continue;
            }

            // Check for ExecServerMessage (field 2 of AgentServerMessage)
            let mut exec_server_data: Option<&[u8]> = None;
            for f in crate::wire::iter_fields(&payload) {
                if f.field == 2 && f.wire == 2 {
                    exec_server_data = Some(f.data);
                    break;
                }
            }
            if let Some(data) = exec_server_data
                && let Ok(msg) = crate::wire::decode_exec_server_message(data)
                && let Some((id, exec_id, mcp_args)) =
                    exec::handle_exec(msg, tools, &outbound_tx).await
            {
                if in_thinking {
                    let _ = tx.send(Ok(StreamEvent::ThinkingEnd)).await;
                    in_thinking = false;
                }
                // Cursor echoes the advertised wire name in `name`,
                // but the original registry name is carried in
                // `tool_name`. Prefer the latter so sanitizing a
                // name for Cursor's identifier grammar does not
                // break local MCP dispatch.
                let bare_tool_name =
                    resolve_native_tool_name(&mcp_args.name, &mcp_args.tool_name, tools);
                let corr_request_id = format!("{}:{}:{}", stream_uuid, id, exec_id);
                active_tool_calls += 1;
                last_meaningful = Instant::now();
                if tx
                    .send(Ok(StreamEvent::NativeToolCall {
                        request_id: corr_request_id,
                        tool_name: bare_tool_name,
                        input: mcp_args.args,
                    }))
                    .await
                    .is_err()
                {
                    break 'read;
                }
            }
        }
    }

    let _ = stop_tx.send(());
    let _ = sender.await;
    conn_task.abort();

    if in_thinking {
        let _ = tx.send(Ok(StreamEvent::ThinkingEnd)).await;
    }

    if let Some(err) = stream_error {
        anyhow::bail!("{err}");
    }
    if let Some(err) = error_message {
        anyhow::bail!("Cursor agent stream error: {err}");
    }
    if !status.is_success() {
        anyhow::bail!("Cursor agent request failed with HTTP {status}");
    }
    if !terminal_frame && !idle_finished {
        anyhow::bail!(
            "Cursor agent stream ended without a terminal frame{}",
            if got_text { " after text output" } else { "" }
        );
    }

    let _ = tx
        .send(Ok(StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        }))
        .await;
    Ok(())
}
