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
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/turn.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests.rs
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
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests.rs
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
mod turn;
#[cfg(test)]
mod turn_tests;

use endpoint::stream_debug;
pub(crate) use endpoint::{agent_host, cli_client_version};
pub(crate) use exec::resolve_native_tool_name;
pub(crate) use request::resolve_model_id;
pub(crate) use request::routed_prompt;
use request::{
    HEARTBEAT_INTERVAL, build_run_frames, heartbeat_frame, resolve_model_id_with_catalog,
};
pub(crate) use response::extract_thinking_text;
use response::{extract_answer_text, next_frame};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
pub(crate) use turn::PreAcceptanceAuth;

use anyhow::{Context, Result, anyhow};
use bytes::Bytes;
use tokio::sync::mpsc;
use tokio::time::{Instant, interval_at};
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

async fn emit(tx: &mpsc::Sender<Result<StreamEvent>>, event: StreamEvent) -> Result<()> {
    tx.send(Ok(event))
        .await
        .map_err(|_| anyhow!("Cursor stream consumer closed"))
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

    emit(
        &tx,
        StreamEvent::ConnectionType {
            connection: "native http2 (agent)".to_string(),
        },
    )
    .await?;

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
    // A dropped consumer cancels this future, including during setup. Scope
    // the HTTP/2 driver to it so it cannot outlive the turn on any exit path.
    let mut driver = tokio::task::JoinSet::new();
    driver.spawn(connection);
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

    let (response, mut send_stream) = h2
        .send_request(request, false)
        .context("Failed to send Cursor agent request headers")?;

    emit(&tx, StreamEvent::SessionId(session_id)).await?;

    let prompt = routed_prompt(prompt, system, tools);
    let resolved_model = resolve_model_id_with_catalog(model, fast_override, model_catalog);
    stream_debug(format_args!(
        "model requested={model} resolved={} fast={}",
        resolved_model.id, resolved_model.fast
    ));
    let frames = build_run_frames(&prompt, &resolved_model, &cwd, tools, &request_id)?;
    // RunRequest is the only initial frame. Keep the stream open and write
    // follow-ups directly: enqueueing a result to a detached task did not
    // establish that HTTP/2 had accepted it before the terminal frame.
    for frame in frames {
        send_stream
            .send_data(Bytes::from(frame), false)
            .context("Failed to send Cursor agent request body")?;
    }
    let response = tokio::time::timeout(CONNECT_TIMEOUT, response)
        .await
        .context("Timed out waiting for Cursor agent response headers")?
        .context("Cursor agent request failed before response headers")?;
    read_response(
        response,
        send_stream,
        stream_uuid,
        tools,
        tool_result_rx,
        &tx,
    )
    .await
}

async fn read_response(
    response: http::Response<h2::RecvStream>,
    mut send_stream: h2::SendStream<Bytes>,
    stream_uuid: &str,
    tools: &[jcode_message_types::ToolDefinition],
    tool_result_rx: &mut mpsc::Receiver<jcode_provider_core::NativeToolResult>,
    tx: &mpsc::Sender<Result<StreamEvent>>,
) -> Result<()> {
    stream_debug(format_args!("response status={}", response.status()));
    // Do not interpret an HTTP error body as executable AgentServerMessages.
    turn::check_status(response.status())?;
    let mut in_thinking = false;
    let result = read_frames(
        response.into_body(),
        &mut send_stream,
        stream_uuid,
        tools,
        tool_result_rx,
        tx,
        &mut in_thinking,
    )
    .await;
    if in_thinking {
        emit(tx, StreamEvent::ThinkingEnd).await?;
    }
    result?;
    // Best-effort half-close only after the server's authoritative trailer.
    let _ = send_stream.send_data(Bytes::new(), true);
    emit(
        tx,
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
    )
    .await
}

async fn read_frames(
    mut body: h2::RecvStream,
    send_stream: &mut h2::SendStream<Bytes>,
    stream_uuid: &str,
    tools: &[jcode_message_types::ToolDefinition],
    tool_result_rx: &mut mpsc::Receiver<jcode_provider_core::NativeToolResult>,
    tx: &mpsc::Sender<Result<StreamEvent>>,
    in_thinking: &mut bool,
) -> Result<()> {
    let mut send = |frame: Vec<u8>| {
        send_stream
            .send_data(Bytes::from(frame), false)
            .context("Failed to write Cursor agent stream")
    };
    let mut ticker = interval_at(Instant::now() + HEARTBEAT_INTERVAL, HEARTBEAT_INTERVAL);
    let mut pending = Vec::new();
    // Turn owns the idle, first-text and per-call receipt deadlines, the
    // auth-replay fence and the native tool call identities.
    let mut turn = turn::Turn::new();
    let mut blob_store: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();

    loop {
        let chunk = tokio::select! {
            biased;
            _ = tx.closed() => anyhow::bail!("Cursor stream consumer closed"),
            _ = tokio::time::sleep_until(turn.deadline()) => {
                turn.check_pending().context("Cursor agent timed out waiting for native tool results")?;
                anyhow::bail!("Cursor agent stream timed out before an authoritative terminal frame");
            }
            receipt = tool_result_rx.recv() => {
                let receipt = receipt.context("Cursor native tool result route closed")?;
                turn.send_receipt(receipt, &mut send)?;
                continue;
            }
            _ = ticker.tick() => {
                send(heartbeat_frame())?;
                continue;
            }
            chunk = body.data() => chunk.context(
                "Cursor agent stream ended before an authoritative terminal frame"
            )??,
        };
        body.flow_control().release_capacity(chunk.len())?;
        stream_debug(format_args!("response chunk={}", chunk.len()));
        pending.extend_from_slice(&chunk);
        while let Some((flag, payload, consumed)) = next_frame(&pending)? {
            stream_debug(format_args!(
                "frame flag={flag:#04x} payload_len={}",
                payload.len()
            ));
            pending.drain(..consumed);
            if flag & 0x02 != 0 {
                anyhow::ensure!(pending.is_empty(), "Data after Cursor agent terminal frame");
                return turn.terminal(&payload);
            }
            // Acceptance is monotonic, including after all results have been
            // sent. A late login error must never replay text or native work.
            turn.accept();
            let fields =
                crate::wire::checked_fields(&payload).context("Invalid Cursor agent message")?;
            // ExecServerMessage is field 2 of AgentServerMessage.
            let exec_field = fields.iter().find(|field| field.field == 2);
            if let Some(exec_field) = exec_field {
                anyhow::ensure!(
                    exec_field.wire == 2
                        && fields.iter().filter(|f| matches!(f.field, 1..=4)).count() == 1,
                    "Ambiguous Cursor agent execution message"
                );
            }
            if let Some(text) = extract_answer_text(&payload) {
                if *in_thinking {
                    emit(tx, StreamEvent::ThinkingEnd).await?;
                    *in_thinking = false;
                }
                turn.got_text = true;
                turn.last_progress = Instant::now();
                emit(tx, StreamEvent::TextDelta(text)).await?;
                continue;
            }
            if let Some(thinking) = extract_thinking_text(&payload) {
                if !*in_thinking {
                    emit(tx, StreamEvent::ThinkingStart).await?;
                    *in_thinking = true;
                }
                turn.last_progress = Instant::now();
                emit(tx, StreamEvent::ThinkingDelta(thinking)).await?;
                continue;
            }
            if let Some(used_tokens) = crate::wire::extract_checkpoint_used_tokens(&payload) {
                emit(
                    tx,
                    StreamEvent::TokenUsage {
                        input_tokens: Some(used_tokens),
                        output_tokens: Some(0),
                        cache_read_input_tokens: None,
                        cache_creation_input_tokens: None,
                    },
                )
                .await?;
                continue;
            }
            // KV server messages are emitted throughout a turn, including
            // ordinary chat. They must be acknowledged or Cursor keeps the
            // bidirectional stream alive indefinitely.
            if let Some(kv) = fields.iter().find(|f| f.field == 4 && f.wire == 2) {
                blobs::handle_blob(kv.data, &mut blob_store, &mut send)?;
                continue;
            }

            if let Some(exec_field) = exec_field {
                let msg = crate::wire::decode_exec_server_message(exec_field.data)
                    .context("Invalid Cursor agent execution request")?;
                let Some((id, exec_id, mcp_args)) = exec::handle_exec(msg, tools, &mut send)?
                else {
                    continue;
                };
                if *in_thinking {
                    emit(tx, StreamEvent::ThinkingEnd).await?;
                    *in_thinking = false;
                }
                // Cursor echoes the advertised wire name in `name`,
                // but the original registry name is carried in
                // `tool_name`. Prefer the latter so sanitizing a
                // name for Cursor's identifier grammar does not
                // break local MCP dispatch.
                let bare_tool_name =
                    resolve_native_tool_name(&mcp_args.name, &mcp_args.tool_name, tools);
                anyhow::ensure!(
                    !bare_tool_name.trim().is_empty(),
                    "Cursor native tool call has no tool name"
                );
                let request_id =
                    turn.begin_call(stream_uuid, id, exec_id, mcp_args.tool_call_id)?;
                emit(
                    tx,
                    StreamEvent::NativeToolCall {
                        request_id,
                        tool_name: bare_tool_name,
                        input: mcp_args.args,
                    },
                )
                .await?;
            }
        }
    }
}
