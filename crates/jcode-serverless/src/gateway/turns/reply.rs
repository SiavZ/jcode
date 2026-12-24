// Purpose: Send the result of a finished turn as the terminal stream frame or a plain response.
// Invariants: Streamed and plain replies carry the same body. Only a quota stop before any work is sent as a usage notice.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/turns/reply.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/oplog.rs
// ├── crates/jcode-serverless/src/gateway/turn_stream.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-serverless/src/gateway/usage.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;
use crate::gateway::turn_stream::Emitter;

/// Response text, turn count, served account, served model with its tokens, and response usage.
pub(super) type Outcome = (
    String,
    usize,
    Option<String>,
    Option<(String, Option<u64>)>,
    Option<ResponseUsage>,
);

/// Send the terminal frame or the plain response of a finished turn.
pub(super) async fn send_outcome(
    stream: &mut TcpStream,
    errors: &TurnErrorSink<'_>,
    provider: &str,
    include_response_usage: bool,
    mut events: Option<Emitter>,
    outcome: std::result::Result<Outcome, (&str, anyhow::Error)>,
) -> Result<()> {
    match outcome {
        Ok((response, turn_count, served_account, usage, response_usage)) => {
            let mut out = serde_json::json!({
                "served_account": served_account,
                "session_id": errors.session,
                "tenant_id": errors.tenant,
                "response": response,
                "turn_count": turn_count,
            });
            if let Some(model) = usage
                .as_ref()
                .and_then(|(model, _)| receipt_model(provider, model))
            {
                out["served_model"] = model.into();
            }
            if include_response_usage && let Some(usage) = response_usage {
                out["response_usage"] = serde_json::to_value(usage)?;
            }
            let out = out.to_string();
            if let Some(emitter) = events.as_mut() {
                return emitter.finish(stream, "200 OK", &out).await;
            }
            respond(stream, "200 OK", "application/json", out.as_bytes()).await
        }
        Err((status, error)) => {
            crate::gateway::oplog::log(format!("gateway turn failed ({status}): {error:#}"));
            // Only an ordinary pre-work quota rejection is a usage notice.
            // Downcasting through a terminal context would discard the stop.
            if status == "402 Payment Required"
                && let Some(exhausted) = error.downcast_ref::<crate::gateway::usage::Exhausted>()
            {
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
