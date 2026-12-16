//! Purpose: Dispatch scoped session reads and writes, worker upgrades, turn control and execution.
//! Invariants: Worker upgrades require the expected protocol. Turn handoff, capability and per-tenant rate checks precede execution.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway/sessions.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/cancellation.rs
//! ├── crates/jcode-serverless/src/gateway/handoff.rs
//! ├── crates/jcode-serverless/src/gateway/idle.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/oplog.rs
//! ├── crates/jcode-serverless/src/gateway/turns.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
use super::*;

pub(super) struct Request<'a> {
    pub(super) method: &'a str,
    pub(super) path: &'a str,
    pub(super) body: Vec<u8>,
    pub(super) upgrade_proto: Option<String>,
    pub(super) workdir_header: Option<String>,
    pub(super) env_name_header: Option<String>,
    pub(super) capabilities_header: Option<String>,
    pub(super) version_header: Option<String>,
    pub(super) client_env_header: Option<String>,
    pub(super) turn_id_header: Option<String>,
    pub(super) os_header: Option<&'static str>,
    pub(super) supersede_stale_turn: bool,
    pub(super) stream_turn: bool,
    pub(super) migration: handoff::Headers,
}

pub(super) async fn handle(
    mut stream: TcpStream,
    ctx: TenantContext,
    request: Request<'_>,
    handlers: GatewayHandlers,
    metrics: Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    let Request {
        method,
        path,
        body,
        upgrade_proto,
        workdir_header,
        env_name_header,
        capabilities_header,
        version_header,
        client_env_header,
        turn_id_header,
        os_header,
        supersede_stale_turn,
        stream_turn,
        migration,
    } = request;
    if let Some(rest) = path.strip_prefix("/v1/sessions/") {
        if let Some((session_id, tail)) = rest.split_once("/turns/")
            && let Some(turn_id) = tail.strip_suffix("/progress")
        {
            return cancellation::handle_progress(
                &mut stream,
                &ctx,
                method,
                session_id,
                turn_id,
                &metrics,
            )
            .await;
        }
        if let Some((session_id, tail)) = rest.split_once("/turns/")
            && let Some(turn_id) = tail.strip_suffix("/interleave")
        {
            return cancellation::handle_interleave(
                &mut stream,
                &ctx,
                method,
                session_id,
                turn_id,
                &body,
                &metrics,
            )
            .await;
        }
        if let Some((session_id, tail)) = rest.split_once("/turns/")
            && let Some(turn_id) = tail.strip_suffix("/cancel")
        {
            return cancellation::handle_cancel(
                &mut stream,
                &ctx,
                method,
                session_id,
                turn_id,
                &metrics,
            )
            .await;
        }
        if let Some(session_id) = rest.strip_suffix("/worker") {
            if method != "POST" {
                return respond(
                    &mut stream,
                    "405 Method Not Allowed",
                    "text/plain",
                    b"method not allowed",
                )
                .await;
            }
            if !valid_session_id(session_id) {
                return respond(
                    &mut stream,
                    "400 Bad Request",
                    "text/plain",
                    b"invalid session id",
                )
                .await;
            }
            if let Err(missing) =
                check_capabilities(capabilities_header.as_deref(), &[CAP_EXEC_WORKER_V1])
            {
                let err_body = serde_json::json!({
                    "error": "missing_capabilities",
                    "missing": missing,
                    "required": [CAP_EXEC_WORKER_V1],
                })
                .to_string();
                return respond(
                    &mut stream,
                    "426 Upgrade Required",
                    "application/json",
                    err_body.as_bytes(),
                )
                .await;
            }
            if upgrade_proto.as_deref() != Some(WORKER_UPGRADE_PROTOCOL) {
                return respond(
                    &mut stream,
                    "426 Upgrade Required",
                    "text/plain",
                    b"expected Upgrade: jcode-exec-worker",
                )
                .await;
            }
            let Some(attach) = handlers.worker_attach else {
                return respond(
                    &mut stream,
                    "501 Not Implemented",
                    "text/plain",
                    b"worker attach handler not configured",
                )
                .await;
            };
            // Only on-demand clients promise not to reconnect automatically on EOF.
            let idle = capabilities_header
                .as_deref()
                .is_some_and(|caps| caps.split(',').any(|cap| cap.trim() == CAP_IDLE_CLOSE_V1))
                .then(|| {
                    metrics
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .idle
                        .track(ctx.tenant_id.as_key(), session_id, false)
                })
                .flatten();
            let shutdown = if idle.is_some() {
                let socket = stream.into_std()?;
                let control = socket.try_clone()?;
                stream = TcpStream::from_std(socket)?;
                Some(control)
            } else {
                None
            };
            let switch_resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: {WORKER_UPGRADE_PROTOCOL}\r\nConnection: Upgrade\r\n\r\n"
            );
            stream.write_all(switch_resp.as_bytes()).await?;
            stream.flush().await?;
            let connection = {
                let mut m = metrics.lock().unwrap_or_else(|e| e.into_inner());
                m.worker_opened(WorkerSnapshot {
                    tenant_id: ctx.tenant_id.as_key().to_string(),
                    session_id: session_id.to_string(),
                    workdir: workdir_header.clone(),
                    connected_at_unix_s: now_unix_s(),
                    idle_since_unix_s: None,
                })
            };
            let attached = attach(
                ctx,
                session_id.to_string(),
                stream,
                workdir_header,
                env_name_header,
                client_env_header,
            );
            tokio::pin!(attached);
            if let (Some(idle), Some(socket)) = (idle, shutdown) {
                tokio::select! {
                    () = &mut attached => {},
                    result = idle.close_when_idle(socket) => {
                        if let Err(error) = result { crate::gateway::oplog::log(format!("gateway idle shutdown: {error}")); }
                        attached.await;
                    }
                }
            } else {
                attached.await;
            }
            metrics
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .worker_closed(connection);
            return Ok(());
        }
        if let Some(session_id) = rest
            .strip_suffix("/turn")
            .or_else(|| rest.strip_suffix("/resume"))
        {
            if rest.ends_with("/resume") != migration.resume.is_some()
                || (migration.resume.is_some()
                    && (!migration.enabled || turn_id_header.is_none() || supersede_stale_turn))
            {
                return respond(
                    &mut stream,
                    "400 Bad Request",
                    "text/plain",
                    b"invalid handoff headers",
                )
                .await;
            }
            if method != "POST" {
                return respond(
                    &mut stream,
                    "405 Method Not Allowed",
                    "text/plain",
                    b"method not allowed",
                )
                .await;
            }
            if !valid_session_id(session_id) {
                return respond(
                    &mut stream,
                    "400 Bad Request",
                    "text/plain",
                    b"invalid session id",
                )
                .await;
            }
            let errors = turns::TurnErrorSink {
                tenant: ctx.tenant_id.as_key(),
                session: session_id,
                metrics: &metrics,
            };
            if let Err(missing) =
                check_capabilities(capabilities_header.as_deref(), &[CAP_TURNS_V1])
            {
                let err_body = serde_json::json!({
                    "error": "missing_capabilities",
                    "missing": missing,
                    "required": [CAP_TURNS_V1],
                })
                .to_string();
                return errors
                    .send(
                        &mut stream,
                        "426 Upgrade Required",
                        "application/json",
                        err_body.as_bytes(),
                        "missing required turn capabilities",
                    )
                    .await;
            }
            let max_rpm = handlers
                .max_turns_per_minute
                .unwrap_or(MAX_TURNS_PER_MINUTE);
            let allowed = metrics
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .check_rate_limit(ctx.tenant_id.as_key(), max_rpm);
            if !allowed {
                return errors
                    .plain(
                        &mut stream,
                        "429 Too Many Requests",
                        "tenant rate limit exceeded",
                    )
                    .await;
            }
            return handle_live_turn(
                &mut stream,
                &ctx,
                session_id,
                &body,
                turn_id_header.as_deref(),
                version_header.as_deref(),
                os_header,
                handlers.turn_executor,
                supersede_stale_turn,
                stream_turn,
                migration,
                metrics,
            )
            .await;
        }
        let session_id = rest;
        if !valid_session_id(session_id) {
            return respond(
                &mut stream,
                "400 Bad Request",
                "text/plain",
                b"invalid session id",
            )
            .await;
        }
        let rel = format!("sessions/{session_id}.json");
        match method {
            "PUT" => match ctx.store.write_scoped(&rel, &body) {
                Ok(_) => {
                    return respond(
                        &mut stream,
                        "200 OK",
                        "application/json",
                        br#"{"saved":true}"#,
                    )
                    .await;
                }
                Err(_) => {
                    return respond(
                        &mut stream,
                        "500 Internal Server Error",
                        "text/plain",
                        b"write failed",
                    )
                    .await;
                }
            },
            "GET" => match ctx.store.read_scoped(&rel) {
                Ok(data) => return respond(&mut stream, "200 OK", "application/json", &data).await,
                Err(_) => {
                    return respond(&mut stream, "404 Not Found", "text/plain", b"not found").await;
                }
            },
            _ => {
                return respond(
                    &mut stream,
                    "405 Method Not Allowed",
                    "text/plain",
                    b"method not allowed",
                )
                .await;
            }
        }
    }

    respond(&mut stream, "404 Not Found", "text/plain", b"not found").await
}
