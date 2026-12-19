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
// └── crates/jcode-serverless/src/gateway/turns_tests.rs
use crate::gateway::*;
use anyhow::{Context, bail};

#[derive(serde::Serialize, serde::Deserialize, Default)]
pub(super) struct StoredTranscript {
    pub(super) turns: Vec<StoredTurn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) context: Option<TurnContext>,
    /// The client's view omits tool rounds executed inside the gateway. Match
    /// this baseline before extending authoritative native history next turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) relay_history: Option<Vec<serde_json::Value>>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct StoredTurn {
    pub(super) prompt: String,
    pub(super) response: String,
}

pub(super) fn load_transcript(ctx: &TenantContext, session_id: &str) -> Result<StoredTranscript> {
    let rel = format!("sessions/{session_id}.json");
    match ctx.store.read_scoped(&rel) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("decode stored transcript"),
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

pub(super) fn store_checkpoint(ctx: &TenantContext, checkpoint: &TurnCheckpoint) -> Result<()> {
    let rel = format!("sessions/{}.checkpoint.json", checkpoint.session_id);
    ctx.store
        .write_scoped(rel, &serde_json::to_vec(checkpoint)?)
        .context("persist turn checkpoint")?;
    Ok(())
}

pub(super) fn store_result(
    ctx: &TenantContext,
    checkpoint: &TurnCheckpoint,
    mut transcript: StoredTranscript,
    result: TurnResult,
) -> Result<session_usage::CompletedTurn> {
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
    transcript.context = result.context;
    transcript.turns.push(StoredTurn {
        prompt: checkpoint.prompt.clone(),
        response: result.response,
    });
    let rel = format!("sessions/{}.json", checkpoint.session_id);
    ctx.store
        .write_scoped(rel, &serde_json::to_vec(&transcript)?)
        .context("persist turn transcript")?;
    // Only clear a checkpoint after the result is durable. A failed recovery
    // must remain discoverable on the next startup rather than disappear.
    store_checkpoint(
        ctx,
        &TurnCheckpoint {
            in_flight: false,
            updated_at_unix_s: now_unix_s(),
            ..checkpoint.clone()
        },
    )?;
    Ok(session_usage::CompletedTurn {
        tenant: ctx.tenant_id.as_key().to_owned(),
        session: checkpoint.session_id.clone(),
        provider: checkpoint.provider.clone(),
        count: transcript.turns.len(),
        usage: result.usage,
    })
}

pub(in crate::gateway) async fn resume_checkpoint(
    ctx: TenantContext,
    checkpoint: TurnCheckpoint,
    executor: &TurnExecutor,
) -> Result<session_usage::CompletedTurn> {
    anyhow::ensure!(
        valid_session_id(&checkpoint.session_id),
        "invalid checkpoint session id"
    );
    let transcript = load_transcript(&ctx, &checkpoint.session_id)?;
    let result = usage::meter(&ctx, async {
        executor(
            ctx.clone(),
            checkpoint.session_id.clone(),
            TurnRequest {
                plan_title: None,
                context: checkpoint.context.clone(),
                prompt: checkpoint.prompt.clone(),
                provider: checkpoint.provider.clone(),
            },
        )
        .await
    })
    .await
    .context("resume checkpoint execution")?;
    store_result(&ctx, &checkpoint, transcript, result)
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
    let crate::CredentialTransport::AuthProxy { endpoint, grant } = &ctx.transport else {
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
