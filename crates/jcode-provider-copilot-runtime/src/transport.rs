// Purpose: Send authenticated requests with retries and translate chat or Responses streams into provider events.
// Invariants: Refresh expired bearer state, preserve tool ordering and record usage only after successful stream processing.
// Outbound module/file tree:
// crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/copilot_usage.rs
// ├── crates/jcode-base/src/provider/stream_timeout.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/routing.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/chat_tool_calls.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-openai/src/stream.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// └── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
use super::*;

impl CopilotApiProvider {
    /// Send a streaming request to Copilot API with retry logic
    pub(super) async fn stream_request(
        &self,
        body: Value,
        uses_responses_api: bool,
        is_user_initiated: bool,
        has_images: bool,
        tx: mpsc::Sender<Result<StreamEvent>>,
    ) {
        use jcode_message_types::ConnectionPhase;
        use jcode_provider_core::attempt_tracker::while_consumer_open;

        if while_consumer_open(&tx, self.wait_for_init())
            .await
            .is_none()
        {
            return;
        }
        // A concurrent catalog refresh or picker change must not relabel the
        // outgoing payload or attribute a rejection to the wrong model.
        let Some(model) = body["model"].as_str() else {
            drop(
                tx.send(Err(anyhow::anyhow!("Missing Copilot request model")))
                    .await,
            );
            return;
        };
        let initiator = if is_user_initiated { "user" } else { "agent" };

        const MAX_RETRIES: u32 = 3;
        const RETRY_BASE_DELAY_MS: u64 = 1000;
        let mut last_error: Option<anyhow::Error> = None;
        let mut attempted_auth_refresh = false;

        let report_error = async |error| {
            if tx.send(Err(error)).await.is_err() {
                jcode_base::logging::debug("Copilot stream receiver closed before error delivery");
            }
        };
        for attempt in 0..MAX_RETRIES {
            if tx.is_closed() {
                return;
            }
            if attempt > 0 {
                let delay = jcode_provider_core::attempt_tracker::retry_backoff_delay(
                    attempt,
                    RETRY_BASE_DELAY_MS,
                );
                jcode_base::logging::info(&format!(
                    "Retrying Copilot API request (attempt {}/{}) after {}ms",
                    attempt + 1,
                    MAX_RETRIES,
                    delay.as_millis()
                ));
                if tx
                    .send(Ok(StreamEvent::ConnectionPhase {
                        phase: ConnectionPhase::Retrying {
                            attempt: attempt + 1,
                            max: MAX_RETRIES,
                        },
                    }))
                    .await
                    .is_err()
                {
                    return;
                }
                if !jcode_provider_core::attempt_tracker::wait_to_retry(&tx, delay).await {
                    return;
                }
            }

            jcode_base::logging::info(&format!(
                "Copilot request: X-Initiator={} model={}",
                initiator, model
            ));

            let bearer_token = match self.get_bearer_token().await {
                Ok(t) => t,
                Err(e) => {
                    report_error(e).await;
                    return;
                }
            };

            let request_id = Uuid::new_v4().to_string();

            // Retries use a fresh unpooled client: the fault that broke
            // attempt N (e.g. TLS BadRecordMac from a corrupting middlebox)
            // may also have poisoned other idle pooled connections opened
            // through the same path, so reusing the shared pool can fail
            // identically. A fresh client guarantees a new TCP+TLS connection.
            let attempt_client = if attempt == 0 {
                self.client.clone()
            } else {
                jcode_provider_core::fresh_transport_client()
            };

            let mut request = attempt_client
                .post(self.inference_url(uses_responses_api))
                .header("Authorization", format!("Bearer {}", bearer_token))
                .header("Editor-Version", copilot_auth::EDITOR_VERSION)
                .header("Editor-Plugin-Version", copilot_auth::EDITOR_PLUGIN_VERSION)
                .header(
                    "Copilot-Integration-Id",
                    copilot_auth::COPILOT_INTEGRATION_ID,
                )
                .header("Content-Type", "application/json")
                .header("X-Initiator", initiator)
                .header("X-Request-Id", &request_id)
                .header("Openai-Intent", "conversation-panel")
                .header("Openai-Organization", "github-copilot")
                .header("X-GitHub-Api-Version", COPILOT_API_VERSION)
                .header("Vscode-Sessionid", &self.session_id)
                .header("Vscode-Machineid", &self.machine_id);
            if has_images {
                request = request.header("Copilot-Vision-Request", "true");
            }
            let Some(resp) = while_consumer_open(&tx, request.json(&body).send()).await else {
                return;
            };

            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    // Full anyhow chain ({:#}) so a `.context(...)`-wrapped
                    // transport cause (e.g. TLS BadRecordMac) is visible to the
                    // retry classifier.
                    let error_str = format!("{e:#}").to_lowercase();
                    if is_retryable_error(&error_str) && attempt + 1 < MAX_RETRIES {
                        jcode_base::logging::info(&format!(
                            "Transient Copilot error, will retry: {}",
                            e
                        ));
                        last_error = Some(anyhow::anyhow!("Copilot API request failed: {}", e));
                        continue;
                    }
                    report_error(anyhow::anyhow!("Copilot API request failed: {}", e)).await;
                    return;
                }
            };

            let status = resp.status();

            if !status.is_success() {
                let Some(body_text) =
                    while_consumer_open(&tx, jcode_base::util::http_error_body(resp, "HTTP error"))
                        .await
                else {
                    return;
                };
                // A nested stop is not an expired token. Inspect the body before
                // invalidating shared credentials or dispatching another POST.
                if let Ok(envelope) = serde_json::from_str::<Value>(&body_text)
                    && let Some(error) = model_rejection(model, &envelope)
                {
                    report_error(error).await;
                    return;
                }
                if !attempted_auth_refresh && Self::should_refresh_bearer(status, &body_text) {
                    attempted_auth_refresh = true;
                    *self.bearer_token.write().await = None;
                    jcode_base::logging::info("Copilot bearer token expired, refreshing...");
                    last_error = Some(anyhow::anyhow!("Copilot auth error (HTTP {})", status));
                    continue;
                }
                let error_str =
                    format!("Copilot API error (HTTP {}): {}", status, body_text).to_lowercase();
                if is_retryable_error(&error_str) && attempt + 1 < MAX_RETRIES {
                    jcode_base::logging::info(&format!(
                        "Retryable Copilot HTTP error: {}",
                        error_str
                    ));
                    last_error = Some(anyhow::anyhow!(
                        "Copilot API error (HTTP {}): {}",
                        status,
                        body_text
                    ));
                    continue;
                }
                report_error(anyhow::anyhow!(
                    "Copilot API error (HTTP {}): {}",
                    status,
                    body_text
                ))
                .await;
                return;
            }

            // Send connection type event
            if tx
                .send(Ok(StreamEvent::ConnectionType {
                    connection: format!("copilot-api ({})", model),
                }))
                .await
                .is_err()
            {
                return;
            }
            if tx
                .send(Ok(StreamEvent::ServingRoute {
                    model: model.to_owned(),
                    auth_method: jcode_provider_core::ServingAuth::Oauth,
                }))
                .await
                .is_err()
            {
                return;
            }

            // Track whether this attempt streams replay-visible output so a
            // mid-stream transport fault can roll the partial output back on
            // the consumer before the retry replays the response from the top.
            let (attempt_tx, attempt_guard) =
                jcode_provider_core::attempt_tracker::track_attempt_output(tx.clone());

            // Process SSE stream - returns Err on timeout/stream errors
            let stream = async {
                if uses_responses_api {
                    self.process_responses_sse_stream(resp, attempt_tx).await
                } else {
                    self.process_sse_stream(resp, attempt_tx, model).await
                }
            };
            let Some(stream_result) = while_consumer_open(&tx, stream).await else {
                return;
            };
            match stream_result {
                Ok(()) => {
                    // The attempt completed successfully. Only retry paths
                    // need the replay-output flag returned by the guard.
                    attempt_guard.finish().await;
                    return;
                }
                Err(e) => {
                    let Some(saw_output) = attempt_guard
                        .finish_checked(&tx, Some(&format!("{e:#}")))
                        .await
                    else {
                        return;
                    };
                    // Full anyhow chain ({:#}) so a `.context(...)`-wrapped
                    // transport cause (e.g. TLS BadRecordMac) is visible to the
                    // retry classifier.
                    let error_str = format!("{e:#}").to_lowercase();
                    if is_retryable_error(&error_str) && attempt + 1 < MAX_RETRIES {
                        if saw_output {
                            // Partial output already reached the consumer; tell
                            // it to discard the partial attempt so the retried
                            // response replays cleanly instead of duplicating.
                            jcode_base::logging::warn(&format!(
                                "Copilot stream failed after partial output (attempt {}/{}); rolling back partial attempt and retrying: {}",
                                attempt + 1,
                                MAX_RETRIES,
                                e
                            ));
                            if tx
                                .send(Ok(StreamEvent::RetryRollback {
                                    attempt: attempt + 2,
                                    max: MAX_RETRIES,
                                }))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        } else {
                            jcode_base::logging::info(&format!(
                                "Copilot stream failed (attempt {}/{}), will retry: {}",
                                attempt + 1,
                                MAX_RETRIES,
                                e
                            ));
                        }
                        last_error = Some(e);
                        continue;
                    }
                    report_error(e).await;
                    return;
                }
            }
        }

        // All retries exhausted
        if let Some(e) = last_error {
            report_error(anyhow::anyhow!(
                "Copilot: failed after {} retries: {}",
                MAX_RETRIES,
                e
            ))
            .await;
        }
    }

    async fn process_responses_sse_stream(
        &self,
        resp: reqwest::Response,
        tx: mpsc::Sender<Result<StreamEvent>>,
    ) -> Result<()> {
        use futures::StreamExt;

        let timeout = jcode_base::provider::stream_idle_timeout();
        let mut stream =
            jcode_provider_openai::stream::OpenAIResponsesStream::new(resp.bytes_stream());
        let mut input_tokens = 0;
        let mut output_tokens = 0;

        loop {
            let event = match tokio::time::timeout(timeout, stream.next()).await {
                Ok(Some(event)) => event?,
                Ok(None) => break,
                Err(_) => anyhow::bail!(
                    "Stream read timeout: no data received for {} seconds",
                    timeout.as_secs()
                ),
            };
            if matches!(event, StreamEvent::Error { .. }) {
                drop(tx.send(Ok(event)).await);
                return Ok(());
            }
            if let StreamEvent::TokenUsage {
                input_tokens: input,
                output_tokens: output,
                ..
            } = &event
            {
                input_tokens = input.unwrap_or(0);
                output_tokens = output.unwrap_or(0);
            }
            tx.send(Ok(event))
                .await
                .map_err(|_| anyhow::anyhow!("Stream receiver dropped"))?;
        }

        jcode_base::copilot_usage::record_request(input_tokens, output_tokens, true);
        Ok(())
    }

    pub(super) async fn process_sse_stream(
        &self,
        resp: reqwest::Response,
        tx: mpsc::Sender<Result<StreamEvent>>,
        model: &str,
    ) -> Result<()> {
        use futures::StreamExt;

        // Idle timeout between streamed chunks. Configurable via
        // `[provider] stream_idle_timeout_secs` / `JCODE_STREAM_IDLE_TIMEOUT_SECS`
        // so slow reasoning models don't trip a premature timeout (issue #434).
        let sse_chunk_timeout = jcode_base::provider::stream_idle_timeout();

        let mut stream = resp.bytes_stream();
        let mut buffer = String::new();
        let mut utf8 = jcode_base::util::Utf8StreamDecoder::new();
        let mut tools = jcode_provider_core::chat_tool_calls::IndexedToolCalls::default();
        let mut pending = std::collections::VecDeque::new();
        let mut stop_reason = None;
        let mut input_tokens = 0;
        let mut output_tokens = 0;
        let mut saw_any_data = false;
        let mut error_event = false;

        'stream: loop {
            let eof = match tokio::time::timeout(sse_chunk_timeout, stream.next()).await {
                Ok(Some(Ok(chunk))) => {
                    saw_any_data = true;
                    buffer.push_str(&utf8.decode(&chunk));
                    false
                }
                Ok(Some(Err(e))) => anyhow::bail!("Stream error: {e}"),
                Ok(None) => {
                    buffer.push_str(&utf8.flush());
                    buffer.push('\n');
                    true
                }
                Err(_) => {
                    jcode_base::logging::warn(&format!(
                        "Copilot SSE stream timed out (no data for {}s, saw_data={})",
                        sse_chunk_timeout.as_secs(),
                        saw_any_data
                    ));
                    anyhow::bail!(
                        "Stream read timeout: no data received for {} seconds",
                        sse_chunk_timeout.as_secs()
                    );
                }
            };

            while let Some(line_end) = buffer.find('\n') {
                let line: String = buffer.drain(..=line_end).collect();
                let line = line.trim_end();
                if let Some(event) = line.strip_prefix("event:") {
                    error_event = event.trim() == "error";
                    continue;
                }
                let Some(data) = jcode_base::util::sse_data_line(line) else {
                    continue;
                };
                if error_event {
                    anyhow::bail!("Copilot: {data}");
                }
                if data.trim() == "[DONE]" {
                    break 'stream;
                }
                if data.trim().is_empty() {
                    continue;
                }
                let parsed: Value = serde_json::from_str(data)
                    .map_err(|e| anyhow::anyhow!("Copilot stream error: invalid JSON: {e}"))?;
                if !parsed["error"].is_null() || parsed["type"] == "error" {
                    if let Some(error) = model_rejection(model, &parsed) {
                        return Err(error);
                    }
                    let message = jcode_provider_core::recovery::error_envelope_stop(&parsed)
                        .map(|stop| stop.marker())
                        .or_else(|| parsed["error"]["message"].as_str())
                        .or_else(|| parsed["error"].as_str())
                        .or_else(|| parsed["message"].as_str())
                        .unwrap_or("Unknown Copilot error");
                    anyhow::bail!("Copilot API error: {message}");
                }
                let usage = &parsed["usage"];
                input_tokens = usage["prompt_tokens"].as_u64().unwrap_or(input_tokens);
                output_tokens = usage["completion_tokens"].as_u64().unwrap_or(output_tokens);
                let Some(choices) = parsed["choices"].as_array() else {
                    continue;
                };
                for choice in choices {
                    let delta = &choice["delta"];
                    for error in [&choice["error"], &delta["error"]] {
                        if !error.is_null() {
                            anyhow::bail!("Copilot: {error}");
                        }
                    }
                    if choice["finish_reason"] == "error" {
                        anyhow::bail!("Copilot: completion failed");
                    }
                    if let Some(content) = delta["content"].as_str().filter(|s| !s.is_empty()) {
                        pending.push_back(StreamEvent::TextDelta(content.to_string()));
                    }
                    if let Some(calls) = delta["tool_calls"].as_array() {
                        for call in calls {
                            tools.apply(call, &mut pending);
                        }
                    }
                    // Usage or an error may follow the finish reason.
                    if let Some(finish) = choice["finish_reason"].as_str().filter(|s| !s.is_empty())
                    {
                        stop_reason = Some(
                            match finish {
                                "stop" => "end_turn",
                                "tool_calls" => "tool_use",
                                "length" => "max_tokens",
                                other => other,
                            }
                            .to_string(),
                        );
                    }
                }
                while let Some(event) = pending.pop_front() {
                    tx.send(Ok(event))
                        .await
                        .map_err(|_| anyhow::anyhow!("Stream receiver dropped"))?;
                }
            }
            if eof {
                anyhow::ensure!(
                    stop_reason.is_some(),
                    "Copilot stream error: premature EOF before finish reason or [DONE]"
                );
                break;
            }
        }

        tools.finish(&mut pending);
        if input_tokens > 0 || output_tokens > 0 {
            pending.push_back(StreamEvent::TokenUsage {
                input_tokens: Some(input_tokens),
                output_tokens: Some(output_tokens),
                cache_creation_input_tokens: None,
                cache_read_input_tokens: None,
            });
        }
        pending.push_back(StreamEvent::MessageEnd { stop_reason });
        for event in pending {
            tx.send(Ok(event))
                .await
                .map_err(|_| anyhow::anyhow!("Stream receiver dropped"))?;
        }
        jcode_base::copilot_usage::record_request(input_tokens, output_tokens, true);
        Ok(())
    }
}
