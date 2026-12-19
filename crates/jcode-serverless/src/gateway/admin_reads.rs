// Purpose: Serve saved sessions, transcript views and turn ledgers to authenticated operators.
// Invariants: Require a configured nonempty admin token and validate the session path before reading.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/admin_reads.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/admin.rs
// ├── crates/jcode-serverless/src/gateway/cancellation.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── crates/jcode-serverless/src/gateway/session_index.rs
// ├── crates/jcode-serverless/src/gateway/turn_log.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/admin_reads.rs
// ├── crates/jcode-serverless/src/gateway.rs
// └── crates/jcode-serverless/src/gateway/request.rs
//! Purpose: Serve authenticated operator session, transcript and turn-ledger reads.
use super::*;
pub(super) async fn handle(
    stream: &mut TcpStream,
    storage_root: PathBuf,
    path: &str,
    admin_token_hdr: Option<String>,
    handlers: &GatewayHandlers,
    metrics: &Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    // Operator resume menu: summaries of every saved transcript. Admin token required.
    if path == "/v1/admin/sessions" {
        let authorized = handlers.admin_token.as_ref().is_some_and(|expected| {
            !expected.expose().is_empty()
                && admin_token_hdr
                    .as_ref()
                    .is_some_and(|p| ct_eq(p.as_bytes(), expected.expose().as_bytes()))
        });
        if !authorized {
            return respond(
                stream,
                "403 Forbidden",
                "text/plain",
                b"admin token required",
            )
            .await;
        }
        let root = storage_root.clone();
        let list =
            tokio::task::spawn_blocking(move || session_index::saved_sessions(&root)).await?;
        let json = serde_json::to_vec(&list)?;
        return respond(stream, "200 OK", "application/json", &json).await;
    }

    // Operator transcript viewer. Unlike status, this always requires a configured token.
    if let Some(rest) = path.strip_prefix("/v1/admin/session/") {
        let authorized = handlers.admin_token.as_ref().is_some_and(|expected| {
            !expected.expose().is_empty()
                && admin_token_hdr
                    .as_ref()
                    .is_some_and(|p| ct_eq(p.as_bytes(), expected.expose().as_bytes()))
        });
        if !authorized {
            return respond(
                stream,
                "403 Forbidden",
                "text/plain",
                b"admin token required",
            )
            .await;
        }
        let Some(file) = admin_session_path(&storage_root, rest) else {
            return respond(stream, "400 Bad Request", "text/plain", b"bad session path").await;
        };
        // Sample activity before disk. If the turn finishes during these reads,
        // either the cleared checkpoint wins or the viewer will poll again.
        let registry = Arc::clone(
            &metrics
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cancellations,
        );
        let progress = rest
            .split_once('/')
            .and_then(|(tenant, session)| registry.admin_progress(tenant, session));
        let checkpoint = tokio::fs::read(file.with_extension("checkpoint.json"))
            .await
            .map_or_else(
                |error| {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        crate::gateway::oplog::log(format!(
                            "Admin transcript read unavailable: {error}"
                        ));
                    }
                    None
                },
                Some,
            );
        let transcript = tokio::fs::read(&file).await.map_or_else(
            |error| {
                if error.kind() != std::io::ErrorKind::NotFound {
                    crate::gateway::oplog::log(format!(
                        "Admin transcript read unavailable: {error}"
                    ));
                }
                None
            },
            Some,
        );
        return match admin_transcript_view(transcript, checkpoint, progress) {
            Some(body) => respond(stream, "200 OK", "application/json", &body).await,
            None => {
                respond(
                    stream,
                    "404 Not Found",
                    "text/plain",
                    b"no saved transcript",
                )
                .await
            }
        };
    }

    // Per-session turn ledger: requested vs served model, account, outcome.
    if let Some(rest) = path.strip_prefix("/v1/admin/turns/") {
        let authorized = handlers.admin_token.as_ref().is_some_and(|expected| {
            !expected.expose().is_empty()
                && admin_token_hdr
                    .as_ref()
                    .is_some_and(|p| ct_eq(p.as_bytes(), expected.expose().as_bytes()))
        });
        if !authorized {
            return respond(
                stream,
                "403 Forbidden",
                "text/plain",
                b"admin token required",
            )
            .await;
        }
        let Some((tenant, session)) = rest
            .split_once('/')
            .filter(|(t, s)| valid_session_id(t) && valid_session_id(s))
        else {
            return respond(stream, "400 Bad Request", "text/plain", b"bad session path").await;
        };
        let (root, tenant, session) = (storage_root.clone(), tenant.to_owned(), session.to_owned());
        let entries =
            tokio::task::spawn_blocking(move || turn_log::read(&root, &tenant, &session)).await?;
        let json = serde_json::to_vec(&entries)?;
        return respond(stream, "200 OK", "application/json", &json).await;
    }

    respond(stream, "404 Not Found", "text/plain", b"unknown admin read").await
}
