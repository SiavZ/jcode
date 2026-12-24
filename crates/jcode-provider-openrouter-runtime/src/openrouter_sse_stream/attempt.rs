// Purpose: Send one authenticated streaming request and forward its events until the terminal event, error or idle timeout.
// Invariants: Stop waiting when the receiving channel closes. Lower a declined default output limit once, and fail the attempt on a transient in-stream error instead of forwarding it.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-core/src/transport.rs
// ├── crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/retry_policy.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_retry_tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
use super::*;
use futures::Stream;
use jcode_provider_core::attempt_tracker::while_consumer_open;
use jcode_provider_openrouter::stream::OpenRouterStream;
use std::pin::Pin;

#[expect(
    clippy::too_many_arguments,
    reason = "stream helpers thread transport, auth, request, event channel, and pin state explicitly"
)]
pub(super) async fn stream_response(
    client: Client,
    api_base: String,
    auth: ProviderAuth,
    send_openrouter_headers: bool,
    conversation_id: &str,
    request: &mut Value,
    can_adjust_limit: bool,
    azure_responses: bool,
    tx: mpsc::Sender<Result<StreamEvent>>,
    provider_pin: Arc<Mutex<Option<ProviderPin>>>,
    model: String,
    responses_api: bool,
    spend: &mut AttemptUsage,
) -> Result<()> {
    use jcode_message_types::ConnectionPhase;
    let _ = tx
        .send(Ok(StreamEvent::ConnectionPhase {
            phase: ConnectionPhase::SendingRequest,
        }))
        .await;
    let connect_start = std::time::Instant::now();
    let stream_idle_timeout =
        endpoint_idle_timeout(&api_base, jcode_base::provider::stream_idle_timeout());

    let route = if azure_responses || responses_api {
        "responses"
    } else {
        "chat/completions"
    };
    let request_kind = if azure_responses {
        "Azure OpenAI Responses"
    } else {
        "OpenAI-compatible chat"
    };
    let url = format!("{}/{}", api_base, route);
    let mut req = apply_kimi_coding_agent_headers(
        auth.apply(
            client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept-Encoding", "identity"),
        )
        .await?,
        &api_base,
        Some(&model),
    );

    if send_openrouter_headers {
        req = req
            .header("HTTP-Referer", "https://github.com/jcode")
            .header("X-Title", "jcode");
    }
    req = apply_opencode_session_header(req, &api_base, conversation_id);
    req = apply_grok_cli_turn_headers(req, &auth, &model, conversation_id);

    // Clone only headers and transport, before serializing the (possibly very
    // large) conversation. Taking this builder makes the correction single-use.
    let mut adjustment = can_adjust_limit.then(|| req.try_clone()).flatten();
    let response = loop {
        let send = jcode_provider_core::transport::send_with_initial_response_timeout(
            req.json(request),
            stream_idle_timeout,
        );
        // Auth above can persist rotated credentials. Cancel the network wait,
        // not the credential commit, if the request owner goes away.
        let Some(response) = while_consumer_open(&tx, send).await else {
            return Ok(());
        };
        let response = response.with_context(|| {
            let hint = if azure_responses {
                "Hint: check the Azure deployment and that the endpoint supports /openai/v1/responses."
            } else {
                local_endpoint_troubleshooting_hint(&api_base, &model)
            };
            format!(
                "Failed to send {request_kind} request\n  endpoint: {url}\n  model: {model}\n  auth: {}\n{hint}",
                auth.label()
            )
        })?;

        let connect_ms = connect_start.elapsed().as_millis();
        jcode_base::logging::info(&format!(
            "HTTP connection established in {}ms (status={})",
            connect_ms,
            response.status()
        ));

        if response.status().is_success() {
            break response;
        }
        let status = response.status();
        let same_endpoint = response.url().as_str() == url;
        // Some providers (e.g. Openference) send the requested delay only in
        // the JSON body (`retry_after_seconds`) with no `Retry-After` header,
        // so the header hint is preferred and the body is the fallback.
        let header_retry_after = jcode_provider_core::retry_after::retry_after(response.headers());
        let Some(body) = while_consumer_open(
            &tx,
            jcode_base::util::http_error_body(response, "HTTP error"),
        )
        .await
        else {
            return Ok(());
        };
        let retry_after = header_retry_after
            .or_else(|| jcode_provider_core::retry_after::retry_after_body(&body));
        if status == reqwest::StatusCode::PAYMENT_REQUIRED
            && same_endpoint
            && retry_after.is_none()
            && let Some(retry) = adjustment.take()
            && let Some(limit) = affordable_output_limit(&body)
            && jcode_provider_core::recovery::turn_stop(&body).is_none()
            && !tx.is_closed()
        {
            jcode_base::logging::info(&format!(
                "OpenRouter declined the default output limit, retrying once with max_tokens={limit}"
            ));
            request["max_tokens"] = Value::from(limit);
            req = retry;
            continue;
        }
        let hint = if azure_responses && !matches!(status.as_u16(), 401..=403 | 429 | 500..=599) {
            "Hint: check the Azure deployment and that the endpoint supports /openai/v1/responses."
        } else {
            response_hint(status.as_u16(), &body, &api_base, &model)
        };
        return Err(jcode_provider_core::retry_after::error_with_retry_after(
            format!(
                "{request_kind} request failed\n  endpoint: {}\n  model: {}\n  auth: {}\n  status: {}\n  response: {}\n{}",
                url,
                model,
                auth.label(),
                status,
                body,
                hint
            ),
            retry_after,
        ));
    };

    // Use the resolved auth for this exact POST. Looking up the profile or
    // environment again could report a later edit or a different session.
    if tx
        .send(Ok(StreamEvent::ServingRoute {
            model: request["model"].as_str().unwrap_or(&model).to_owned(),
            auth_method: access_method(&auth, &api_base),
        }))
        .await
        .is_err()
    {
        return Ok(());
    }
    let _ = tx
        .send(Ok(StreamEvent::ConnectionPhase {
            phase: ConnectionPhase::WaitingForResponse,
        }))
        .await;

    // SSE comments and status frames produce no event, but they prove that the
    // server is still working, so measure silence on the raw bytes.
    let last_bytes = Arc::new(Mutex::new(tokio::time::Instant::now()));
    let received = Arc::clone(&last_bytes);
    let body = response.bytes_stream().inspect(move |chunk| {
        if chunk.as_ref().is_ok_and(|bytes| !bytes.is_empty()) {
            *received
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = tokio::time::Instant::now();
        }
    });
    let mut stream: Pin<Box<dyn Stream<Item = Result<StreamEvent>> + Send>> = if azure_responses {
        Box::pin(jcode_provider_openai::stream::OpenAIResponsesStream::new(
            body,
        ))
    } else if responses_api {
        Box::pin(super::super::opencode_go_responses::ResponsesStream::new(
            body,
        ))
    } else {
        Box::pin(OpenRouterStream::new(body, model.clone(), provider_pin))
    };

    // Idle timeout between streamed chunks. Configurable so slow reasoning
    // models (e.g. DeepSeek) that think silently for minutes before emitting
    // tokens don't trip a premature timeout (issue #196). Resolved from
    // `[provider] stream_idle_timeout_secs` / `JCODE_STREAM_IDLE_TIMEOUT_SECS`,
    // defaulting to 180s. Shared with the native provider paths (issue #434).
    let idle_timeout_secs = stream_idle_timeout.as_secs();

    let mut saw_message_end = false;
    loop {
        // Time the consumer spent on earlier events is not server silence.
        let waiting_since = tokio::time::Instant::now();
        let silence = || {
            let last_bytes = *last_bytes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            last_bytes.max(waiting_since).elapsed()
        };
        let next_event = async {
            loop {
                let wait = stream_idle_timeout.saturating_sub(silence());
                match tokio::time::timeout(wait, stream.next()).await {
                    Err(_) if silence() < stream_idle_timeout => {}
                    next => break next,
                }
            }
        };
        let Some(next) = while_consumer_open(&tx, next_event).await else {
            return Ok(());
        };
        let event = match next {
            // An error event inside a 200 stream (a proxy relaying the
            // upstream's 503, or a provider's "deploying" notice) ends the
            // turn if forwarded. When it is transient, fail this attempt
            // instead so the retry loop resends it. Azure Responses errors are
            // classified by `azure_response_failure` below instead.
            Ok(Some(Ok(StreamEvent::Error {
                message,
                retry_after_secs,
            }))) if !azure_responses && is_retryable_error(&message.to_lowercase()) => {
                let wait = retry_after_secs
                    .map(std::time::Duration::from_secs)
                    .or_else(|| {
                        is_deploy_message(&message.to_lowercase()).then_some(deploy_retry_wait())
                    });
                return Err(jcode_provider_core::retry_after::error_with_retry_after(
                    format!(
                        "OpenAI-compatible stream error\n  endpoint: {}\n  model: {}\n  auth: {}\n  error: {}",
                        url,
                        model,
                        auth.label(),
                        message
                    ),
                    wait.map(jcode_provider_core::retry_after::RetryAfter::after),
                ));
            }
            Ok(Some(Ok(event))) => event,
            Ok(Some(Err(e))) => anyhow::bail!(
                "OpenAI-compatible stream error\n  endpoint: {}\n  model: {}\n  auth: {}\n  error: {:#}",
                url,
                model,
                auth.label(),
                e
            ),
            Ok(None) => break, // stream ended normally
            Err(_) => {
                jcode_base::logging::warn(&format!(
                    "OpenRouter SSE stream timed out (no data for {}s)",
                    idle_timeout_secs
                ));
                anyhow::bail!(
                    "OpenAI-compatible stream timeout\n  endpoint: {}\n  model: {}\n  auth: {}\n  timeout: no data received for {} seconds\n{}",
                    url,
                    model,
                    auth.label(),
                    idle_timeout_secs,
                    local_endpoint_troubleshooting_hint(&api_base, &model)
                );
            }
        };
        spend.observe(&event);
        if matches!(
            event,
            StreamEvent::MessageEnd { .. } | StreamEvent::Error { .. }
        ) && let Some(receipt) = spend.finish().await
            && tx.send(Ok(receipt)).await.is_err()
        {
            return Ok(());
        }
        if azure_responses {
            if let StreamEvent::Error {
                message,
                retry_after_secs,
            } = &event
            {
                return Err(azure_response_failure(message, *retry_after_secs));
            }
            if matches!(event, StreamEvent::MessageEnd { .. }) {
                saw_message_end = true;
            }
        }
        let failed = matches!(event, StreamEvent::Error { .. });
        if tx.send(Ok(event)).await.is_err() || failed {
            return Ok(());
        }
        if saw_message_end {
            break;
        }
    }

    if azure_responses && !saw_message_end {
        return Err(anyhow::Error::new(AzureResponseFailure {
            retryable: true,
            source: anyhow::anyhow!(
                "Azure OpenAI Responses stream ended before response.completed"
            ),
        }));
    }

    Ok(())
}
