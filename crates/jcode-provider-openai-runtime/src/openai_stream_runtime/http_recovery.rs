// Purpose: Route host requests through the SSE transport and replay an opaque WebSocket rejection once over HTTPS.
// Invariants: Tenant endpoint overrides stay outside the host entry. Forward errors and retry timing without reentering the retry loop.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/http_recovery.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/http_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/http_idle.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/opaque_recovery.rs
use super::*;

pub(crate) async fn stream_response(
    client: Client,
    credentials: Arc<RwLock<CodexCredentials>>,
    account_pin: AccountPinSlot,
    request: &Value,
    initial_status_detail: String,
    tx: mpsc::Sender<Result<StreamEvent>>,
) -> Result<(), OpenAIStreamFailure> {
    stream_response_explicit(
        client,
        credentials,
        account_pin,
        request,
        initial_status_detail,
        tx,
        None,
    )
    .await
}

/// This is intentionally outside the generic retry loop. Even a transient
/// failure of this single HTTPS attempt must not schedule another replay.
pub(crate) async fn recover_opaque_ws_rejection(
    credentials: Arc<RwLock<CodexCredentials>>,
    account_pin: AccountPinSlot,
    request: &Value,
    tx: &mpsc::Sender<Result<StreamEvent>>,
) {
    emit_status_detail(tx, "opaque websocket rejection: trying HTTPS once").await;
    jcode_base::logging::warn(
        "OpenAI opaque websocket rejection before response: one full-request HTTPS recovery",
    );
    let (recovery_tx, mut recovery_rx) = mpsc::channel(100);
    let recovery = stream_response(
        jcode_provider_core::fresh_transport_client(),
        credentials,
        account_pin,
        request,
        "https recovery: opaque websocket rejection".into(),
        recovery_tx,
    );
    tokio::pin!(recovery);
    let mut failed = false;
    let mut failure_detail = None;
    let mut retry_after_secs = None;
    let mut finished = false;
    loop {
        tokio::select! {
            _ = tx.closed() => return,
            result = &mut recovery, if !finished => {
                if let Err(error) = result {
                    failed = true;
                    failure_detail = Some(match error {
                        OpenAIStreamFailure::Other(error) | OpenAIStreamFailure::FallbackToHttps(error) => format!("{error:#}"),
                        OpenAIStreamFailure::OpaqueWsRejection => "invalid_request_error: Invalid request".into(),
                    });
                }
                finished = true;
            }
            event = recovery_rx.recv() => match event {
                Some(Ok(StreamEvent::Error { message, retry_after_secs: retry_after })) => {
                    failed = true;
                    failure_detail = Some(message);
                    retry_after_secs = retry_after;
                    break;
                },
                Some(Err(error)) => {
                    failed = true;
                    failure_detail = Some(error.to_string());
                    break;
                },
                Some(event) => { if tx.send(event).await.is_err() { return; } }
                None => break,
            }
        }
    }
    jcode_base::logging::info(&format!(
        "OpenAI opaque websocket HTTPS recovery finished: success={} failure={}",
        !failed,
        failure_detail.as_deref().unwrap_or("none")
    ));
    if failed {
        emit_status_detail(tx, "opaque websocket rejection: HTTPS recovery failed").await;
        send_best_effort(
            tx,
            Ok(StreamEvent::Error {
                message: format!(
                    "invalid_request_error: Invalid request; HTTPS recovery failed: {}",
                    failure_detail.as_deref().unwrap_or("unknown failure")
                ),
                retry_after_secs,
            }),
        )
        .await;
    }
}
