// Purpose: Load scoped transcripts, persist turn checkpoints and replay in-flight requests through the executor.
// Invariants: Default only on missing transcripts and append a durable result before clearing the checkpoint.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/turns/checkpoint.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/metrics/host.rs
// ├── crates/jcode-serverless/src/gateway/session_usage.rs
// ├── crates/jcode-serverless/src/gateway/turn_types.rs
// ├── crates/jcode-serverless/src/gateway/usage.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: TCP auth proxy [runtime]
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/turns/checkpoint.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-serverless/src/gateway/turns_tests.rs
// └── crates/jcode-serverless/src/gateway/turns_tests/recovery.rs
use crate::gateway::*;
use anyhow::{Context, bail};

#[derive(serde::Serialize, serde::Deserialize, Default)]
pub(in crate::gateway) struct StoredTranscript {
    pub(in crate::gateway) turns: Vec<StoredTurn>,
    // Written atomically with the last reply. Never infer identity from prompt text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_served_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_served_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) context: Option<TurnContext>,
    /// The client's view omits tool rounds executed inside the gateway. Match
    /// this baseline before extending authoritative native history next turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) relay_history: Option<Vec<serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_response_usage: Option<ResponseUsage>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(in crate::gateway) struct StoredTurn {
    pub(in crate::gateway) prompt: String,
    pub(in crate::gateway) response: String,
}

/// Worker inference uses a client-supplied model description, not a native
/// serving receipt. Never treat a route, transcript prompt or usage cost as one.
pub(super) fn receipt_model<'a>(provider: &str, model: &'a str) -> Option<&'a str> {
    (matches!(provider, "anthropic" | "openai") && valid_served_model(model)).then_some(model)
}

pub(super) fn load_transcript(ctx: &TenantContext, session_id: &str) -> Result<StoredTranscript> {
    let rel = format!("sessions/{session_id}.json");
    match ctx.store().read_scoped(&rel) {
        Ok(bytes) => {
            let mut transcript: StoredTranscript =
                serde_json::from_slice(&bytes).context("decode stored transcript")?;
            // The legacy session API also accepts arbitrary arrays. Only a
            // named, gateway-reserved field can ever carry a response receipt.
            if !bytes.trim_ascii_start().starts_with(b"{") {
                transcript.last_response_usage = None;
            }
            Ok(transcript)
        }
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(StoredTranscript::default())
        }
        Err(error) => Err(error).context("read stored transcript"),
    }
}

/// Read-only reattachment after a broken stream. Never return a continuation
/// token, start an executor, or substitute another turn's last response.
pub(in crate::gateway) async fn handle_result(
    stream: &mut TcpStream,
    ctx: &TenantContext,
    method: &str,
    session_id: &str,
    turn_id: &str,
    receipts: response_usage::ReceiptHeaders,
    metrics: &Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    if method != "GET" {
        return respond(
            stream,
            "405 Method Not Allowed",
            "text/plain",
            b"method not allowed",
        )
        .await;
    }
    if !valid_session_id(session_id) || !valid_session_id(turn_id) {
        return respond(stream, "400 Bad Request", "text/plain", b"invalid id").await;
    }
    let registry = metrics
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .cancellations
        .clone();
    let (status, body) = if let Some(mut progress) =
        registry.result_progress(ctx.tenant_id().as_key(), session_id, turn_id)
    {
        if !receipts.serving_model {
            progress.served_model = None;
        }
        ("202 Accepted", serde_json::to_vec(&progress)?)
    } else {
        let transcript = load_transcript(ctx, session_id)?;
        let Some(last) = transcript
            .turns
            .last()
            .filter(|_| transcript.last_turn_id.as_deref() == Some(turn_id))
        else {
            return respond(stream, "404 Not Found", "text/plain", b"no matching result").await;
        };
        let mut result = serde_json::json!({
            "session_id": session_id, "turn_id": turn_id,
            "response": last.response, "served_account": transcript.last_served_account,
        });
        if let Some(model) = transcript
            .last_served_model
            .filter(|m| valid_served_model(m))
        {
            if receipts.serving_model {
                result["served_model"] = model.into();
            }
            if receipts.include_usage()
                && let Some(usage) = transcript.last_response_usage.filter(|u| !u.is_empty())
            {
                result["response_usage"] = serde_json::to_value(usage)?;
            }
        }
        ("200 OK", serde_json::to_vec(&result)?)
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&body).await?;
    Ok(())
}

fn validate_checkpoint(ctx: &TenantContext, cp: &TurnCheckpoint) -> Result<()> {
    anyhow::ensure!(
        ctx.tenant_id().as_key() == cp.tenant_id && valid_session_id(&cp.session_id),
        "invalid checkpoint scope"
    );
    Ok(())
}

pub(super) fn store_checkpoint(ctx: &TenantContext, checkpoint: &TurnCheckpoint) -> Result<()> {
    validate_checkpoint(ctx, checkpoint)?;
    let rel = format!("sessions/{}.checkpoint.json", checkpoint.session_id);
    ctx.store()
        .replace_scoped(rel, &serde_json::to_vec(checkpoint)?)
        .context("persist turn checkpoint")?;
    Ok(())
}

/// A tool can have external effects before the first live event. Consume the
/// queue identity under the session lease, not in the asynchronous event sink.
pub(super) fn seal_dispatch(
    ctx: &TenantContext,
    checkpoint: &TurnCheckpoint,
    in_flight: bool,
) -> Result<()> {
    store_checkpoint(
        ctx,
        &TurnCheckpoint {
            pending_dispatch: None,
            pending_turn_id: None,
            in_flight,
            updated_at_unix_s: now_unix_s(),
            ..checkpoint.clone()
        },
    )
}

pub(super) fn store_result(
    ctx: &TenantContext,
    checkpoint: &TurnCheckpoint,
    mut transcript: StoredTranscript,
    result: TurnResult,
) -> Result<(session_usage::CompletedTurn, Option<ResponseUsage>)> {
    validate_checkpoint(ctx, checkpoint)?;
    transcript.relay_history = checkpoint.context.as_ref().map(|context| {
        let mut history = context.history.clone();
        history.push(context.current_message.clone().unwrap_or_else(|| {
            serde_json::json!({
                "role": "user",
                "content": [{"type": "text", "text": checkpoint.prompt}],
            })
        }));
        history.push(serde_json::json!({
            "role": "assistant",
            "content": [{"type": "text", "text": result.response}],
        }));
        history
    });
    transcript.last_turn_id = checkpoint.pending_turn_id.clone();
    transcript.last_served_account = result.served_account;
    transcript.last_served_model = result
        .usage
        .as_ref()
        .and_then(|usage| receipt_model(&checkpoint.provider, &usage.model))
        .map(str::to_owned);
    // Replace or clear the counters in the same write as the identity and
    // reply. A later exact lookup can opt in independently of the POST.
    transcript.last_response_usage = result
        .usage
        .as_ref()
        .and_then(|usage| usage.response_usage)
        .filter(|usage| {
            transcript
                .last_turn_id
                .as_deref()
                .is_some_and(valid_session_id)
                && transcript.last_served_model.is_some()
                && !usage.is_empty()
        });
    transcript.context = result.context;
    transcript.turns.push(StoredTurn {
        prompt: checkpoint.prompt.clone(),
        response: result.response,
    });
    let rel = format!("sessions/{}.json", checkpoint.session_id);
    ctx.store()
        .replace_scoped(rel, &serde_json::to_vec(&transcript)?)
        .context("persist turn transcript")?;
    // Only clear a checkpoint after the result is durable. A failed recovery
    // must remain discoverable on the next startup rather than disappear.
    seal_dispatch(ctx, checkpoint, false)?;
    let turn = session_usage::CompletedTurn {
        tenant: ctx.tenant_id().as_key().to_owned(),
        session: checkpoint.session_id.clone(),
        provider: checkpoint.provider.clone(),
        count: transcript.turns.len(),
        usage: result.usage,
    };
    Ok((turn, transcript.last_response_usage))
}

/// Turns submitted without an ID must use the same registry key after recovery.
pub(super) fn cancellation_token(turn_id: Option<&str>) -> &str {
    turn_id.unwrap_or("")
}

pub(in crate::gateway) async fn resume_checkpoint(
    ctx: TenantContext,
    checkpoint: TurnCheckpoint,
    executor: &TurnExecutor,
    admission: Option<&TurnAdmission>,
    metrics: &StdMutex<GatewayMetrics>,
) -> Result<session_usage::CompletedTurn> {
    validate_checkpoint(&ctx, &checkpoint)?;
    anyhow::ensure!(checkpoint.can_dispatch(), "checkpoint not safe to dispatch");
    let lease =
        handoff::Lease::acquire(&ctx, &checkpoint.session_id)?.context("session already owned")?;
    // Inventory is a snapshot. A new submission may have replaced it before
    // this task got the lease, including an identical prompt in the same second.
    let saved: TurnCheckpoint = serde_json::from_slice(&ctx.store().read_scoped(format!(
        "sessions/{}.checkpoint.json",
        checkpoint.session_id
    ))?)?;
    validate_checkpoint(&ctx, &saved)?;
    anyhow::ensure!(
        saved.can_dispatch()
            && saved.pending_dispatch == checkpoint.pending_dispatch
            && saved.session_id == checkpoint.session_id
            && saved.provider == checkpoint.provider,
        "stale checkpoint"
    );
    let checkpoint = saved;
    let token = cancellation_token(checkpoint.pending_turn_id.as_deref());
    let mut request = TurnRequest {
        plan_title: None,
        context: checkpoint.context.clone(),
        prompt: checkpoint.prompt.clone(),
        provider: checkpoint.provider.clone(),
    };
    if let Err(warning) = request.guard_chat_keys() {
        seal_dispatch(&ctx, &checkpoint, false)?;
        bail!(warning);
    }
    lease.admit(token, None).await?;
    let transcript = load_transcript(&ctx, &checkpoint.session_id)?;
    // Register the original cancellation identity before waiting for admission.
    let mut active = {
        let mut m = metrics.lock().unwrap_or_else(|e| e.into_inner());
        let active =
            m.cancellations
                .register(&checkpoint.tenant_id, &checkpoint.session_id, token)?;
        m.active_turns += 1;
        m.total_turns += 1;
        active
    };
    let result = tokio::select! {
        biased;
        _ = active.signal.wait_for(|cancelled| *cancelled) => Err(anyhow::anyhow!("turn explicitly cancelled")),
        result = async {
            let _guard = match admission {
                Some(acquire) => Some(acquire(ctx.clone(), checkpoint.session_id.clone()).await?),
                None => None,
            };
            seal_dispatch(&ctx, &checkpoint, true)?;
            usage::meter(&ctx, cancellation::with_live_progress(active.progress.clone(), async {
                metrics.lock().unwrap_or_else(|e| e.into_inner()).resumed_on_boot += 1;
                executor(ctx.clone(), checkpoint.session_id.clone(), request).await
            })).await
        } => result,
    };
    {
        let mut m = metrics.lock().unwrap_or_else(|e| e.into_inner());
        m.active_turns = m.active_turns.saturating_sub(1);
        m.turn_finished(&checkpoint.tenant_id, &checkpoint.session_id, now_unix_s());
        m.failed_turns += u64::from(result.is_err());
    }
    if result.is_err() {
        seal_dispatch(&ctx, &checkpoint, false)?;
    }
    let result = result.context("resume checkpoint execution")?;
    store_result(&ctx, &checkpoint, transcript, result).map(|(turn, _)| turn)
}

pub(super) async fn execute_turn(
    ctx: &TenantContext,
    session_id: &str,
    req: &TurnRequest,
    executor: Option<TurnExecutor>,
) -> Result<TurnResult> {
    if let Some(executor) = executor {
        return executor(ctx.clone(), session_id.to_string(), req.clone()).await;
    }
    anyhow::ensure!(
        req.context.is_none(),
        "native conversation context requires an agent executor"
    );
    let crate::CredentialTransport::AuthProxy { endpoint, grant } = ctx.transport() else {
        bail!("missing auth proxy transport");
    };
    let proxy_addr = endpoint.strip_prefix("http://").unwrap_or(endpoint);
    let mut proxy_sock = TcpStream::connect(proxy_addr)
        .await
        .context("connect auth proxy")?;
    let upstream_body = serde_json::json!({ "prompt": req.prompt }).to_string();
    let http_req = format!(
        "POST /v1/messages HTTP/1.1\r\nHost: {proxy_addr}\r\n{}: {}\r\n{}: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        GRANT_HEADER,
        grant.expose(),
        crate::auth_proxy::PROVIDER_HEADER,
        req.provider,
        upstream_body.len(),
        upstream_body
    );
    proxy_sock.write_all(http_req.as_bytes()).await?;
    proxy_sock.flush().await?;
    let mut raw_resp = String::new();
    proxy_sock.read_to_string(&mut raw_resp).await?;
    let (head, body) = raw_resp
        .split_once("\r\n\r\n")
        .context("malformed auth proxy response")?;
    anyhow::ensure!(head.starts_with("HTTP/1.1 200"), "auth proxy rejected turn");
    Ok(TurnResult {
        usage: None,
        served_account: None,
        response: body.to_string(),
        context: None,
    })
}
