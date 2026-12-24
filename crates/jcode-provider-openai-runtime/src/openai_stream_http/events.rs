// Purpose: Forward the SSE events of one accepted Responses request through the terminal message.
// Invariants: Count heartbeat traffic for idle detection and require a completion marker before accepting EOF.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_http/events.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/stream.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_diagnostics.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/persistent_reasoning.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_http/events.rs
// └── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
use super::*;

/// Forward one accepted response until its terminal event.
#[expect(
    clippy::too_many_arguments,
    reason = "the accepted request's identity, timing and usage state travel with its body"
)]
pub(super) async fn forward_events(
    tx: mpsc::Sender<Result<StreamEvent>>,
    request: &Value,
    response: reqwest::Response,
    round: &mut Round<'_>,
    request_model: String,
    catalog_scope: String,
    idle_timeout: Duration,
    stream_started_at: Instant,
    response_ids: Vec<(&'static str, String)>,
    mut usage_recorder: Option<UsageRecorder>,
) -> Result<(), OpenAIStreamFailure> {
    let tenant = round.tenant_endpoint.is_some();
    let requested_tier = request
        .get("service_tier")
        .and_then(Value::as_str)
        .map(str::to_owned);

    // Stream the response
    let mut stream = OpenAIResponsesStream::new(response.bytes_stream())
        .with_persistent_reasoning(persistent_reasoning::enabled(request));
    if round.video.is_some() {
        stream.capture_output();
    }
    let mut saw_message_end = false;
    let mut progress = StreamProgress::new();

    // Idle timeout between nonempty transport chunks, including SSE comments
    // and status frames that do not yield agent events. Without this, a silently dead
    // connection (or a provider that never emits) would hang forever; with a
    // hardcoded short value, slow reasoning models that think silently for
    // minutes get cancelled prematurely. Resolved from
    // `[provider] stream_idle_timeout_secs` / `JCODE_STREAM_IDLE_TIMEOUT_SECS`
    // (issue #434).
    use futures::StreamExt;
    loop {
        let remaining_idle = idle_timeout.saturating_sub(stream.transport_idle_for());
        let Some(next) =
            while_consumer_open(&tx, tokio::time::timeout(remaining_idle, stream.next())).await
        else {
            return Ok(());
        };
        let result = match next {
            Ok(Some(result)) => result,
            Ok(None) => break, // stream ended normally
            Err(_) => {
                // next() may consume comments or unhandled status events without
                // yielding. They still prove the transport is alive. Do not
                // cancel a live response just because it has no visible output.
                if stream.transport_idle_for() < idle_timeout {
                    continue;
                }
                let mut fields = vec![
                    ("transport_bytes", stream.transport_bytes().to_string()),
                    (
                        "transport_idle_ms",
                        stream.transport_idle_for().as_millis().to_string(),
                    ),
                    ("model", request_model.clone()),
                    ("idle_timeout_secs", idle_timeout.as_secs().to_string()),
                    (
                        "elapsed_ms",
                        stream_started_at.elapsed().as_millis().to_string(),
                    ),
                ];
                fields.extend(progress.fields());
                fields.extend(response_ids.iter().cloned());
                log_openai_stream_lifecycle(
                    jcode_base::logging::LogLevel::Warn,
                    "https_stream_idle_timeout",
                    fields,
                );
                return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
                    "Stream read timeout: no data received for {} seconds",
                    idle_timeout.as_secs()
                )));
            }
        };
        match result {
            Ok(mut event) => {
                bind_requested_service_tier(&mut event, &requested_tier);
                progress.record_event(&event);
                if matches!(event, StreamEvent::MessageEnd { .. }) {
                    saw_message_end = true;
                }
                if let StreamEvent::Error {
                    message,
                    retry_after_secs,
                } = &event
                {
                    // An error frame ends the response. Do not wait for EOF
                    // or turn a terminal failure into a second timeout error.
                    if jcode_provider_core::recovery::turn_stop(message).is_some() {
                        return Err(OpenAIStreamFailure::Other(anyhow::Error::msg(
                            message.clone(),
                        )));
                    }
                    if !tenant
                        && let Some(model_name) = request.get("model").and_then(|m| m.as_str())
                    {
                        maybe_record_runtime_model_unavailable_from_stream_error(
                            &catalog_scope,
                            model_name,
                            message,
                        );
                    }
                    if is_retryable_error(&message.to_lowercase()) {
                        log_openai_stream_lifecycle(
                            jcode_base::logging::LogLevel::Warn,
                            "https_stream_retryable_error",
                            vec![
                                ("model", request_model.clone()),
                                (
                                    "error",
                                    if tenant {
                                        "<tenant upstream error omitted>".to_owned()
                                    } else {
                                        message.clone()
                                    },
                                ),
                                (
                                    "elapsed_ms",
                                    stream_started_at.elapsed().as_millis().to_string(),
                                ),
                            ],
                        );
                        return Err(OpenAIStreamFailure::stream_error(
                            message,
                            *retry_after_secs,
                        ));
                    }
                    drop(tx.send(Ok(event)).await);
                    return Ok(());
                }
                if let Some(recorder) = &mut usage_recorder {
                    recorder.observe_and_send(&event, &tx).await;
                }
                if let Some(exchange) = round.video.as_deref_mut() {
                    exchange.observe(&mut event);
                    if saw_message_end && exchange.needs_read(stream.take_completed_output()) {
                        // Internal continuation, not the end of the agent's turn.
                        break;
                    }
                }
                if tx.send(Ok(event)).await.is_err() {
                    // Receiver dropped, stop streaming
                    log_openai_stream_lifecycle(
                        jcode_base::logging::LogLevel::Warn,
                        "consumer_dropped",
                        vec![
                            ("model", request_model.clone()),
                            ("transport", "https".to_string()),
                            (
                                "elapsed_ms",
                                stream_started_at.elapsed().as_millis().to_string(),
                            ),
                        ],
                    );
                    return Ok(());
                }
                // Completion is authoritative, even when the HTTP connection
                // remains open. Waiting for EOF can turn success into a timeout.
                if saw_message_end {
                    break;
                }
            }
            Err(e) => {
                let mut fields = vec![
                    ("model", request_model.clone()),
                    (
                        "error",
                        if tenant {
                            "<tenant upstream error omitted>".to_owned()
                        } else {
                            format!("{e:#}")
                        },
                    ),
                    (
                        "elapsed_ms",
                        stream_started_at.elapsed().as_millis().to_string(),
                    ),
                ];
                fields.extend(progress.fields());
                fields.extend(response_ids.iter().cloned());
                log_openai_stream_lifecycle(
                    jcode_base::logging::LogLevel::Warn,
                    "https_stream_error",
                    fields,
                );
                // The SSE parser already attaches "Stream error". Keep its typed
                // cause for transport classification, retries and tenant redaction.
                return Err(OpenAIStreamFailure::Other(e));
            }
        }
    }

    if !saw_message_end {
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Warn,
            "https_eof_before_message_end",
            vec![
                ("model", request_model.clone()),
                (
                    "elapsed_ms",
                    stream_started_at.elapsed().as_millis().to_string(),
                ),
            ],
        );
        return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
            "OpenAI HTTPS stream ended before message completion marker"
        )));
    }

    log_openai_stream_lifecycle(
        jcode_base::logging::LogLevel::Info,
        "https_stream_complete",
        vec![
            ("model", request_model),
            (
                "elapsed_ms",
                stream_started_at.elapsed().as_millis().to_string(),
            ),
        ],
    );
    Ok(())
}
