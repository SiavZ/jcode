// Purpose: Validate and dispatch progress reads, interleaves and cancellation requests.
// Invariants: Check the verb and both identifiers before accessing the tenant registry.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/cancellation/routes.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/cancellation.rs
// ├── crates/jcode-serverless/src/gateway/metrics.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/gateway/cancellation/routes.rs
// └── crates/jcode-serverless/src/gateway/cancellation.rs
use super::*;

/// `GET /v1/sessions/<sid>/turns/<tid>/progress`: live counters, 404 once done.
pub(in crate::gateway) async fn handle_progress(
    stream: &mut TcpStream,
    ctx: &TenantContext,
    method: &str,
    session_id: &str,
    turn_id: &str,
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
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid session or turn id",
        )
        .await;
    }
    let registry = Arc::clone(
        &metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancellations,
    );
    match registry.progress(ctx.tenant_id().as_key(), session_id, turn_id) {
        Some(progress) => {
            let body = serde_json::to_vec(&progress)?;
            respond(stream, "200 OK", "application/json", &body).await
        }
        None => respond(stream, "404 Not Found", "text/plain", b"no active turn").await,
    }
}

/// `POST /v1/sessions/<sid>/turns/<tid>/interleave`: inject a message into
/// the running turn at its next safe point. 409 once the turn has finished,
/// so the client falls back to sending it as the next turn.
pub(in crate::gateway) async fn handle_interleave(
    stream: &mut TcpStream,
    ctx: &TenantContext,
    method: &str,
    session_id: &str,
    turn_id: &str,
    body: &[u8],
    metrics: &Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    if method != "POST" {
        return respond(
            stream,
            "405 Method Not Allowed",
            "text/plain",
            b"method not allowed",
        )
        .await;
    }
    if !valid_session_id(session_id) || !valid_session_id(turn_id) {
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid session or turn id",
        )
        .await;
    }
    let Ok(request) = serde_json::from_slice::<InterleaveRequest>(body) else {
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid interleave",
        )
        .await;
    };
    if request.content.trim().is_empty() && request.images.is_empty() {
        return respond(stream, "400 Bad Request", "text/plain", b"empty interleave").await;
    }
    if let Some(warning) = jcode_provider_metadata::chat_key_warning(&request.content) {
        return respond(stream, "400 Bad Request", "text/plain", warning.as_bytes()).await;
    }
    if !matches!(
        request.display_role.as_deref(),
        None | Some("user" | "jarvis_user")
    ) {
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid interleave role",
        )
        .await;
    }
    let registry = Arc::clone(
        &metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancellations,
    );
    if registry.interleave(ctx.tenant_id().as_key(), session_id, turn_id, request) {
        respond(
            stream,
            "202 Accepted",
            "application/json",
            br#"{"queued":true}"#,
        )
        .await
    } else {
        respond(stream, "409 Conflict", "text/plain", b"turn not running").await
    }
}

pub(in crate::gateway) async fn handle_cancel(
    stream: &mut TcpStream,
    ctx: &TenantContext,
    method: &str,
    session_id: &str,
    turn_id: &str,
    metrics: &Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    if method != "POST" {
        return respond(
            stream,
            "405 Method Not Allowed",
            "text/plain",
            b"method not allowed",
        )
        .await;
    }
    if !valid_session_id(session_id) || !valid_session_id(turn_id) {
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid session or turn id",
        )
        .await;
    }
    let registry = Arc::clone(
        &metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancellations,
    );
    match registry.cancel(ctx.tenant_id().as_key(), session_id, turn_id) {
        Ok(()) => {
            respond(
                stream,
                "202 Accepted",
                "application/json",
                br#"{"cancelled":true}"#,
            )
            .await
        }
        Err(_) => {
            respond(
                stream,
                "429 Too Many Requests",
                "text/plain",
                b"too many cancellation requests",
            )
            .await
        }
    }
}
