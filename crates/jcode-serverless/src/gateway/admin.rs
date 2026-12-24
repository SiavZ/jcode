//! Purpose: Serve operator log, status, drain and reload requests and project pending turns into transcripts.
//! Invariants: Logs and draining require a nonempty configured token. Status and reload enforce the configured token when present.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway/admin.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/cancellation.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/oplog.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless/src/gateway/admin.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/admin_reads.rs
//! ├── crates/jcode-serverless/src/gateway/request.rs
//! └── crates/jcode-serverless/src/gateway/tests/admin.rs
use super::*;

/// Saved transcripts are only written when a turn completes. Merge the turn
/// checkpoint so sessions whose first (or latest) turn is still running, or
/// died mid-turn, still show their conversation including the pending prompt.
pub(super) fn admin_transcript_view(
    (tenant, session): (&str, &str),
    transcript: Option<Vec<u8>>,
    checkpoint: Option<Vec<u8>>,
    progress: Option<LiveTurnProgress>,
    view: Option<client_view::ClientView>,
) -> Option<Vec<u8>> {
    let checkpoint: Option<serde_json::Value> = checkpoint.and_then(|b| {
        serde_json::from_slice(&b).map_or_else(
            |error| {
                oplog::log(format!(
                    "Saved transcript/checkpoint encoding invalid: {error}"
                ));
                None
            },
            Some,
        )
    });
    let unfinished = checkpoint
        .as_ref()
        .and_then(|c| c.get("unfinished").or_else(|| c.get("in_flight")))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let pending = checkpoint
        .as_ref()
        .filter(|_| unfinished || transcript.is_none());
    let mut saved: serde_json::Value = match &transcript {
        Some(bytes) => serde_json::from_slice(bytes).map_or_else(
            |error| {
                oplog::log(format!(
                    "Saved transcript/checkpoint encoding invalid: {error}"
                ));
                None
            },
            Some,
        )?,
        None => serde_json::json!({ "turns": [] }),
    };
    if let Some(obj) = saved.as_object_mut() {
        obj.remove(session_file::RESPONSE_USAGE_KEY);
        // A user-supplied session file cannot stand in for a client report.
        obj.remove("client_view");
        if let Some(view) = &view {
            let view = serde_json::to_value(view).map_or_else(
                |error| {
                    oplog::log(format!("Client view encoding invalid: {error}"));
                    None
                },
                Some,
            )?;
            obj.insert("client_view".into(), view);
        }
        let awaiting_admission =
            pending.is_some_and(|cp| admin_awaiting_admission(tenant, session, cp));
        // Saved transcripts can be uploaded by clients. Never trust queue fields there.
        obj.remove("pending_dispatch");
        obj.remove("pending_turn_id");
        obj.insert("awaiting_admission".into(), awaiting_admission.into());
    }
    let encode = |mut view| {
        session_index::redact_replay(&mut view);
        serde_json::to_vec(&view).map_or_else(
            |error| {
                oplog::log(format!(
                    "Saved transcript/checkpoint encoding invalid: {error}"
                ));
                None
            },
            Some,
        )
    };
    let Some(cp) = pending else {
        return (transcript.is_some() || view.is_some())
            .then(|| encode(saved))
            .flatten();
    };
    let prompt = cp["prompt"].as_str().unwrap_or("");
    let mut history = cp["context"]["history"]
        .as_array()
        .cloned()
        .or_else(|| {
            saved["context"]["history"]
                .as_array()
                .filter(|h| !h.is_empty())
                .cloned()
        })
        .or_else(|| saved["relay_history"].as_array().cloned())
        .unwrap_or_else(Vec::new);
    match &cp["context"]["current_message"] {
        serde_json::Value::Null if !prompt.is_empty() => history.push(serde_json::json!({
            "role": "user",
            "content": [{"type": "text", "text": prompt}],
        })),
        serde_json::Value::Null => {}
        message => history.push(message.clone()),
    }
    if history.is_empty() {
        return (transcript.is_some() || view.is_some())
            .then(|| encode(saved))
            .flatten();
    }
    // The viewer prefers `context.history`; drop the stale one so the merged
    // relay history (which includes the pending turn) is shown.
    if let Some(obj) = saved.as_object_mut() {
        obj.remove("context");
        obj.insert("relay_history".into(), serde_json::Value::Array(history));
        obj.insert("in_flight".into(), unfinished.into());
        // Only this generation's registry can supply live progress.
        obj.insert("live_progress".into(), serde_json::json!(progress));
        obj.insert("turn_started_at".into(), cp["updated_at_unix_s"].clone());
    }
    encode(saved)
}

// Operator log tail, so production can be diagnosed without host access.
// Always requires a configured admin token.
pub(super) async fn logs(
    mut stream: TcpStream,
    path: &str,
    admin_token_hdr: Option<String>,
    handlers: &GatewayHandlers,
) -> Result<()> {
    let authorized = handlers.admin_token.as_ref().is_some_and(|expected| {
        !expected.expose().is_empty()
            && admin_token_hdr
                .as_ref()
                .is_some_and(|p| ct_eq(p.as_bytes(), expected.expose().as_bytes()))
    });
    if !authorized {
        return respond(
            &mut stream,
            "403 Forbidden",
            "text/plain",
            b"admin token required",
        )
        .await;
    }
    let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");
    let (after, limit) = oplog::parse_query(query);
    let json = serde_json::to_vec(&oplog::tail(after, limit))?;
    respond(&mut stream, "200 OK", "application/json", &json).await
}

pub(super) async fn status(
    mut stream: TcpStream,
    storage_root: PathBuf,
    proxy_endpoint: String,
    admin_token_hdr: Option<String>,
    handlers: &GatewayHandlers,
    metrics: &StdMutex<GatewayMetrics>,
) -> Result<()> {
    if let Some(expected) = &handlers.admin_token {
        match admin_token_hdr {
            None => {
                return respond(
                    &mut stream,
                    "401 Unauthorized",
                    "text/plain",
                    b"missing admin token",
                )
                .await;
            }
            Some(ref provided) if !ct_eq(provided.as_bytes(), expected.expose().as_bytes()) => {
                return respond(
                    &mut stream,
                    "403 Forbidden",
                    "text/plain",
                    b"invalid admin token",
                )
                .await;
            }
            Some(_) => {}
        }
    }
    let mut snap = metrics.lock().unwrap_or_else(|e| e.into_inner()).snapshot(
        handlers
            .admin_token
            .as_ref()
            .is_some_and(|t| !t.expose().is_empty()),
    );
    let proxy_addr = proxy_endpoint
        .strip_prefix("http://")
        .unwrap_or(proxy_endpoint.as_str());
    if let Ok(Ok(mut proxy_sock)) =
        tokio::time::timeout(Duration::from_millis(500), TcpStream::connect(proxy_addr)).await
    {
        let req = format!(
            "GET /v1/vault/summary HTTP/1.1\r\nHost: {proxy_addr}\r\nConnection: close\r\n\r\n"
        );
        if proxy_sock.write_all(req.as_bytes()).await.is_ok() && proxy_sock.flush().await.is_ok() {
            let mut raw = String::new();
            if tokio::time::timeout(
                Duration::from_millis(500),
                proxy_sock.read_to_string(&mut raw),
            )
            .await
            .is_ok()
                && raw.starts_with("HTTP/1.1 200")
                && let Some((_, body_str)) = raw.split_once("\r\n\r\n")
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(body_str)
                && let Ok(mut tenants) =
                    serde_json::from_value::<Vec<VaultTenantSummary>>(v["tenants"].clone())
            {
                // Enrich each tenant entry with their account email from disk.
                for entry in &mut tenants {
                    let meta_path = storage_root
                        .join("tenants")
                        .join(&entry.tenant_id)
                        .join("account.json");
                    if let Ok(raw) = std::fs::read_to_string(&meta_path)
                        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
                        && let Some(email) = v["email"].as_str()
                    {
                        entry.email = Some(email.to_string());
                    }
                }
                snap.vault = tenants;
            }
        }
    }
    let json = serde_json::to_vec(&snap)?;
    respond(&mut stream, "200 OK", "application/json", &json).await
}

pub(super) async fn drain(
    mut stream: TcpStream,
    path: &str,
    admin_token_hdr: Option<String>,
    handlers: &GatewayHandlers,
    metrics: &StdMutex<GatewayMetrics>,
) -> Result<()> {
    if !handlers.admin_token.as_ref().is_some_and(|expected| {
        !expected.expose().is_empty()
            && admin_token_hdr
                .as_ref()
                .is_some_and(|p| ct_eq(p.as_bytes(), expected.expose().as_bytes()))
    }) {
        return respond(
            &mut stream,
            "403 Forbidden",
            "text/plain",
            b"admin token required",
        )
        .await;
    }
    let draining = path == "/v1/admin/drain";
    metrics
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .draining
        .store(draining, std::sync::atomic::Ordering::Release);
    let body = serde_json::json!({"draining":draining}).to_string();
    respond(&mut stream, "200 OK", "application/json", body.as_bytes()).await
}

pub(super) async fn reload(
    mut stream: TcpStream,
    admin_token_hdr: Option<String>,
    handlers: GatewayHandlers,
    body: Vec<u8>,
) -> Result<()> {
    if let Some(expected) = &handlers.admin_token {
        match admin_token_hdr {
            None => {
                return respond(
                    &mut stream,
                    "401 Unauthorized",
                    "text/plain",
                    b"missing admin token",
                )
                .await;
            }
            Some(ref provided) if !ct_eq(provided.as_bytes(), expected.expose().as_bytes()) => {
                return respond(
                    &mut stream,
                    "403 Forbidden",
                    "text/plain",
                    b"invalid admin token",
                )
                .await;
            }
            Some(_) => {}
        }
    }
    let req: ReloadRequest = if body.is_empty() {
        ReloadRequest {
            release_tag: None,
            download_url: None,
        }
    } else {
        let Ok(parsed) = serde_json::from_slice(&body) else {
            return respond(
                &mut stream,
                "400 Bad Request",
                "text/plain",
                b"invalid reload json",
            )
            .await;
        };
        parsed
    };
    let Some(handler) = handlers.reload_handler else {
        return respond(
            &mut stream,
            "501 Not Implemented",
            "text/plain",
            b"reload handler not configured",
        )
        .await;
    };
    match handler(req).await {
        Ok(detail) => {
            let out = serde_json::json!({ "reloading": true, "detail": detail }).to_string();
            respond(
                &mut stream,
                "202 Accepted",
                "application/json",
                out.as_bytes(),
            )
            .await
        }
        Err(err) => {
            let msg = format!("reload failed: {err}");
            respond(
                &mut stream,
                "500 Internal Server Error",
                "text/plain",
                msg.as_bytes(),
            )
            .await
        }
    }
}
