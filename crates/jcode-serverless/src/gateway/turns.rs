// Purpose: Coordinate admission, checkpointing, execution, settlement and streamed or plain replies.
// Invariants: Acquire session ownership before execution and settle counters on successful and failed turns.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/cancellation.rs
// ├── crates/jcode-serverless/src/gateway/client_identity.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/metrics/host.rs
// ├── crates/jcode-serverless/src/gateway/onboarding.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── crates/jcode-serverless/src/gateway/session_usage.rs
// ├── crates/jcode-serverless/src/gateway/turn_log.rs
// ├── crates/jcode-serverless/src/gateway/turn_stream.rs
// ├── crates/jcode-serverless/src/gateway/turn_types.rs
// ├── crates/jcode-serverless/src/gateway/turns/checkpoint.rs
// ├── crates/jcode-serverless/src/gateway/turns/client_error_body_tests.rs
// ├── crates/jcode-serverless/src/gateway/turns/errors.rs
// ├── crates/jcode-serverless/src/gateway/turns_tests.rs
// ├── crates/jcode-serverless/src/gateway/usage.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/sessions.rs
// ├── crates/jcode-serverless/src/gateway/startup.rs
// └── crates/jcode-serverless/src/gateway/turns_tests.rs
//! Durable live-turn execution, crash recovery, and transcript persistence.

use super::*;

mod checkpoint;
mod errors;
pub(super) use checkpoint::resume_checkpoint;
use checkpoint::{execute_turn, load_transcript, store_checkpoint, store_result};
pub(super) use errors::TurnErrorSink;
use errors::{client_error_body, upstream_failure_status};

#[cfg(test)]
mod client_error_body_tests;
#[cfg(test)]
#[path = "turns_tests.rs"]
mod tests;

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_live_turn(
    stream: &mut TcpStream,
    ctx: &TenantContext,
    session_id: &str,
    body: &[u8],
    turn_id: Option<&str>,
    client_version: Option<&str>,
    client_os: Option<&str>,
    executor: Option<TurnExecutor>,
    supersede_stale: bool,
    stream_events: bool,
    migration: handoff::Headers,
    metrics: Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    let errors = TurnErrorSink {
        tenant: ctx.tenant_id.as_key(),
        session: session_id,
        metrics: &metrics,
    };
    let Ok(req) = serde_json::from_slice::<TurnRequest>(body) else {
        return errors
            .plain(stream, "400 Bad Request", "invalid turn json")
            .await;
    };
    if turn_id.is_some_and(|id| !valid_session_id(id)) {
        return errors
            .plain(stream, "400 Bad Request", "invalid turn id")
            .await;
    }
    let _idle_turn = metrics
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .idle
        .track(ctx.tenant_id.as_key(), session_id, true);
    let cancellations = Arc::clone(
        &metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancellations,
    );
    let (tenant_key, token) = (ctx.tenant_id.as_key(), turn_id.unwrap_or(""));
    let registered = if supersede_stale {
        cancellations
            .register_superseding(tenant_key, session_id, token)
            .await
    } else {
        cancellations.register(tenant_key, session_id, token)
    };
    let mut active = match registered {
        Ok(active) => active,
        Err(_) => {
            return errors
                .plain(stream, "409 Conflict", "session already has an active turn")
                .await;
        }
    };
    let lease = match handoff::Lease::acquire(ctx, session_id) {
        Ok(Some(lease)) => lease,
        // Same wire response as a local owner so pre-handoff clients also
        // stop automatic continuation instead of switching providers.
        Ok(None) => {
            return errors
                .plain(stream, "409 Conflict", "session already has an active turn")
                .await;
        }
        Err(_) => {
            return errors
                .plain(
                    stream,
                    "500 Internal Server Error",
                    "session lease unavailable",
                )
                .await;
        }
    };
    let Ok(resumed) = lease.admit(ctx, session_id, token, &req, migration.resume.as_deref()) else {
        return errors
            .plain(stream, "409 Conflict", "invalid or unavailable handoff")
            .await;
    };
    let (resumed, prior_usage) = resumed.unzip();
    let outgoing = Arc::new(StdMutex::new(None));
    let boundary = handoff::Boundary {
        drain: metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .draining
            .clone(),
        enabled: migration.enabled && !token.is_empty(),
        resumed: resumed.into(),
        outgoing: outgoing.clone(),
    };
    let mut receipt = None;
    let started = Instant::now();
    // Clients older than the identity headers (<= 1.5.0) still announce their
    // version and OS in the "# Session Context" reminder they send.
    let reported = if client_version.is_none() || client_os.is_none() {
        super::client_identity::from_turn(&req)
    } else {
        Default::default()
    };
    let client_version = client_version.or(reported.version.as_deref());
    let client_os = client_os.or(reported.os);
    {
        let mut m = metrics.lock().unwrap_or_else(|e| e.into_inner());
        if migration.resume.is_none() {
            m.session_usage.submitted(
                ctx.tenant_id.as_key(),
                session_id,
                &req.prompt,
                client_version,
                client_os,
                req.plan_title.as_deref(),
            );
        }
        m.active_turns += 1;
        m.total_turns += 1;
    }
    let onboarding_dir =
        matches!(ctx.tenant_id, TenantId::Remote(_)).then(|| ctx.store.root().to_owned());
    if let Some(dir) = &onboarding_dir
        && migration.resume.is_none()
    {
        super::onboarding::record_submission(dir, session_id, &req.provider, &req.prompt);
    }
    let checkpoint = TurnCheckpoint {
        tenant_id: ctx.tenant_id.as_key().to_string(),
        session_id: session_id.to_string(),
        context: req.context.clone(),
        prompt: req.prompt.clone(),
        provider: req.provider.clone(),
        // Never recover a consumed continuation by replaying the original prompt.
        in_flight: migration.resume.is_none(),
        updated_at_unix_s: now_unix_s(),
    };
    // Streaming turns commit to 200 + SSE now; the real status travels in the
    // terminal event. Everything before this point still uses plain errors.
    let mut events = if stream_events {
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nX-Accel-Buffering: no\r\nConnection: close\r\n\r\n",
            )
            .await?;
        stream.flush().await?;
        Some(super::turn_stream::Emitter::new(Arc::clone(
            &active.progress,
        )))
    } else {
        None
    };
    let outcome_future = async {
        let transcript = load_transcript(ctx, session_id)
            .map_err(|error| ("500 Internal Server Error", error))?;
        store_checkpoint(ctx, &checkpoint).map_err(|error| ("500 Internal Server Error", error))?;
        let mut result = tokio::select! {
            biased;
            _ = active.signal.wait_for(|cancelled| *cancelled) => {
                // Do not recover an explicitly stopped turn after a restart.
                store_checkpoint(ctx, &TurnCheckpoint {
                    in_flight: false,
                    updated_at_unix_s: now_unix_s(),
                    ..checkpoint.clone()
                }).map_err(|error| ("500 Internal Server Error", error))?;
                return Err(("409 Conflict", anyhow::anyhow!("turn explicitly cancelled")));
            }
            result = super::usage::meter(ctx, super::cancellation::with_live_progress(
                Arc::clone(&active.progress),
                boundary.run(execute_turn(ctx, session_id, &req, executor)),
            )) => {
                if result.as_ref().err().is_some_and(|e| e.downcast_ref::<super::usage::Exhausted>().is_some()) {
                    store_checkpoint(ctx, &TurnCheckpoint {
                        in_flight: false,
                        updated_at_unix_s: now_unix_s(),
                        ..checkpoint.clone()
                    }).map_err(|error| ("500 Internal Server Error", error))?;
                }
                result.map_err(|error| {
                    let status = if error.downcast_ref::<super::usage::Exhausted>().is_some() {
                        "402 Payment Required"
                    } else { upstream_failure_status(&error) };
                    (status, error)
                })?
            }
        };
        handoff::merge_usage(prior_usage.flatten(), &mut result);
        if let Some(state) = outgoing.lock().unwrap_or_else(|e| e.into_inner()).take() {
            store_checkpoint(
                ctx,
                &TurnCheckpoint {
                    in_flight: false,
                    ..checkpoint.clone()
                },
            )
            .map_err(|e| ("500 Internal Server Error", e))?;
            receipt = Some(
                lease
                    .publish(ctx, session_id, token, &req, state, result.usage)
                    .map_err(|e| ("500 Internal Server Error", e))?,
            );
            return Ok((String::new(), 0, None, None));
        }
        let response = result.response.clone();
        let served_account = result.served_account.clone();
        let served_usage = result
            .usage
            .as_ref()
            .map(|usage| (usage.model.clone(), usage.tokens));
        let turn = store_result(ctx, &checkpoint, transcript, result)
            .map_err(|error| ("500 Internal Server Error", error))?;
        let count = turn.count;
        metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session_usage
            .record(turn);
        Ok((response, count, served_account, served_usage))
    };
    let outcome: std::result::Result<_, (&str, anyhow::Error)> = match events.as_mut() {
        Some(emitter) => emitter.drive(stream, outcome_future).await,
        None => outcome_future.await,
    };
    if let Some(token) = receipt {
        {
            let mut m = metrics.lock().unwrap_or_else(|e| e.into_inner());
            m.active_turns = m.active_turns.saturating_sub(1);
            m.turn_finished(ctx.tenant_id.as_key(), session_id, now_unix_s());
        }
        drop(active);
        drop(lease);
        let body = serde_json::json!({"handoff":token}).to_string();
        if let Some(emitter) = events.as_mut() {
            return emitter.finish(stream, "200 OK", &body).await;
        }
        return respond(stream, "200 OK", "application/json", body.as_bytes()).await;
    }
    let status = match &outcome {
        Ok(_) => "200 OK",
        Err((status, _)) => status,
    };
    {
        let mut m = metrics.lock().unwrap_or_else(|e| e.into_inner());
        m.active_turns = m.active_turns.saturating_sub(1);
        let finished_at = now_unix_s();
        m.turn_finished(ctx.tenant_id.as_key(), session_id, finished_at);
        if outcome.is_err() {
            m.failed_turns += 1;
        }
        if m.recent_turns.len() >= 50 {
            m.recent_turns.pop_front();
        }
        m.recent_turns.push_back(TurnSnapshot {
            tenant_id: ctx.tenant_id.as_key().to_string(),
            session_id: session_id.to_string(),
            provider: req.provider.clone(),
            latency_ms: started.elapsed().as_millis() as u64,
            ok: outcome.is_ok(),
            status: status.to_string(),
            at_unix_s: finished_at,
        });
    }
    {
        let storage_root = metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .storage_root
            .clone();
        let (served_account, served_model, tokens, error) = match &outcome {
            Ok((_, _, account, usage)) => (
                account.clone(),
                usage
                    .as_ref()
                    .map(|(model, _)| model.clone())
                    .filter(|m| !m.is_empty()),
                usage.as_ref().and_then(|(_, tokens)| *tokens),
                None,
            ),
            Err((_, error)) => (
                None,
                None,
                None,
                Some(client_error_body(&format!("{error:#}"))),
            ),
        };
        super::turn_log::append(
            std::path::Path::new(&storage_root),
            ctx.tenant_id.as_key(),
            session_id,
            &super::turn_log::TurnLogEntry {
                at_unix_s: now_unix_s(),
                provider: req.provider.clone(),
                requested_model: req
                    .context
                    .as_ref()
                    .and_then(|c| c.route.as_ref())
                    .map(|r| r.model.clone()),
                served_model,
                served_account,
                client_version: client_version.map(str::to_owned),
                client_os: client_os.map(str::to_owned),
                status: status.to_string(),
                error,
                tokens,
                latency_ms: started.elapsed().as_millis() as u64,
            },
        );
    }
    if let Some(dir) = &onboarding_dir {
        let (detail, turn) = match &outcome {
            Ok((_, count, _, _)) => (String::new(), Some(*count as u64)),
            Err((_, error)) => (client_error_body(&format!("{error:#}")), None),
        };
        super::onboarding::record_outcome(
            dir,
            session_id,
            status,
            &detail,
            started.elapsed().as_millis() as u64,
            turn,
        );
    }
    match outcome {
        Ok((response, turn_count, served_account, _)) => {
            let out = serde_json::json!({
                "served_account": served_account,
                "session_id": session_id,
                "tenant_id": ctx.tenant_id.as_key(),
                "response": response,
                "turn_count": turn_count,
            })
            .to_string();
            if let Some(emitter) = events.as_mut() {
                return emitter.finish(stream, "200 OK", &out).await;
            }
            respond(stream, "200 OK", "application/json", out.as_bytes()).await
        }
        Err((status, error)) => {
            crate::gateway::oplog::log(format!("gateway turn failed ({status}): {error:#}"));
            if let Some(exhausted) = error.downcast_ref::<super::usage::Exhausted>() {
                let body = serde_json::to_vec(exhausted)?;
                if let Some(emitter) = events.as_mut() {
                    errors.record(status, &exhausted.to_string());
                    return emitter
                        .finish(stream, status, &String::from_utf8_lossy(&body))
                        .await;
                }
                return errors
                    .send(
                        stream,
                        status,
                        "application/json",
                        &body,
                        &exhausted.to_string(),
                    )
                    .await;
            }
            let body = client_error_body(&format!("{error:#}"));
            let prompt = jcode_provider_core::parse_failover_prompt_message(&body);
            let summary = prompt
                .as_ref()
                .map(|p| p.reason.as_str())
                .unwrap_or_else(|| {
                    body.strip_prefix("turn execution or persistence failed: ")
                        .unwrap_or(&body)
                });
            if let Some(emitter) = events.as_mut() {
                errors.record(status, summary);
                return emitter.finish(stream, status, &body).await;
            }
            errors
                .send(stream, status, "text/plain", body.as_bytes(), summary)
                .await
        }
    }
}
