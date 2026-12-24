// Purpose: Send a complete Responses request and publish the fresh socket for reuse after successful streaming.
// Invariants: Only API activity extends the response deadline. Deliver terminal errors once and never publish an incomplete response chain.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/stream.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_timeout.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── crates/jcode-provider-openai/src/websocket_health.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-tungstenite [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// └── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
use super::*;

use super::handshake::{FreshConnection, serialize_fresh_ws_request};

/// Stream response via WebSocket, saving the connection for reuse.
/// This replaces the old `stream_response_websocket` for the fresh-connection path.
pub(crate) async fn stream_response_websocket_persistent(
    credentials: Arc<RwLock<CodexCredentials>>,
    account_pin: AccountPinSlot,
    request: &Value,
    tx: mpsc::Sender<Result<StreamEvent>>,
    persistent_ws: Arc<Mutex<Option<PersistentWsState>>>,
    input_item_count: usize,
) -> Result<(), OpenAIStreamFailure> {
    let request_credentials = Arc::clone(&credentials);
    let result = after_authentication(
        &tx,
        openai_access_token(&credentials, &account_pin),
        |access_token| {
            stream_response_websocket_authenticated(
                request_credentials,
                request,
                tx.clone(),
                persistent_ws,
                input_item_count,
                access_token,
            )
        },
    )
    .await?;
    result.unwrap_or(Ok(()))
}

async fn stream_response_websocket_authenticated(
    credentials: Arc<RwLock<CodexCredentials>>,
    request: &Value,
    tx: mpsc::Sender<Result<StreamEvent>>,
    persistent_ws: Arc<Mutex<Option<PersistentWsState>>>,
    input_item_count: usize,
    access_token: String,
) -> Result<(), OpenAIStreamFailure> {
    use jcode_message_types::ConnectionPhase;
    let requested_tier = request
        .get("service_tier")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let request_model = request
        .get("model")
        .and_then(|m| m.as_str())
        .map(|m| m.to_string());
    let request_model_label = request_model
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let stream_started_at = Instant::now();
    log_openai_stream_lifecycle(
        jcode_base::logging::LogLevel::Info,
        "fresh_ws_request_start",
        vec![
            ("model", request_model_label.clone()),
            ("transport", "websocket".to_string()),
            ("input_item_count", input_item_count.to_string()),
        ],
    );

    let FreshConnection {
        mut ws_stream,
        identity,
        mut usage_recorder,
        catalog_scope,
        usage_diag,
        usage_exhausted,
    } = handshake::connect(
        &credentials,
        request,
        &tx,
        access_token,
        &request_model_label,
    )
    .await?;
    send_best_effort(
        &tx,
        Ok(StreamEvent::ConnectionType {
            connection: "websocket/persistent-fresh".to_string(),
        }),
    )
    .await;

    let input_item_hashes = persistent_ws_input_item_hashes(
        request
            .get("input")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
    );
    let cache_key = request
        .get("prompt_cache_key")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let Some(request_object) = request.as_object() else {
        return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
            "Invalid websocket request payload shape; expected an object"
        )));
    };

    let request_input_stats = request
        .get("input")
        .and_then(|value| value.as_array())
        .map_or_else(WsInputStats::default, |items| summarize_ws_input(items));

    let request_text = serialize_fresh_ws_request(request_object).map_err(|err| {
        OpenAIStreamFailure::Other(anyhow::anyhow!(
            "Failed to serialize OpenAI websocket request: {}",
            err
        ))
    })?;
    let request_send_started_at = Instant::now();
    emit_connection_phase(&tx, ConnectionPhase::SendingRequest).await;
    let ws_send_timeout = effective_https_idle_timeout(request);
    send_websocket_frame(
        &mut ws_stream,
        WsMessage::Text(request_text),
        ws_send_timeout,
    )
    .await
    .map_err(|err| OpenAIStreamFailure::Other(anyhow::anyhow!(err)))?;
    emit_connection_phase(&tx, ConnectionPhase::WaitingForResponse).await;
    jcode_base::logging::info(&format!(
        "Fresh WS request sent in {}ms ({})",
        request_send_started_at.elapsed().as_millis(),
        request_input_stats.log_fields(),
    ));

    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut saw_response_completed = false;
    let mut saw_api_activity = false;
    let ws_started_at = Instant::now();
    let mut last_api_activity_at = ws_started_at;
    let mut pending: VecDeque<StreamEvent> = VecDeque::new();
    let mut response_id: Option<String> = None;
    let mut response_output = Vec::new();
    let connected_at = Instant::now();
    let mut logged_first_server_event = false;
    let mut response_started = false;
    let ws_completion_timeout_secs = effective_ws_completion_timeout_secs(request);

    loop {
        // Only inactivity ends the stream (see the persistent path):
        // no wall-clock cap on a response that is still producing events.
        if !saw_api_activity
            && ws_started_at.elapsed() >= Duration::from_secs(WEBSOCKET_FIRST_EVENT_TIMEOUT_SECS)
        {
            return Err(OpenAIStreamFailure::FallbackToHttps(anyhow::anyhow!(
                "WebSocket stream did not emit API activity within {}s",
                WEBSOCKET_FIRST_EVENT_TIMEOUT_SECS
            )));
        }

        let timeout_secs = websocket_next_activity_timeout_secs_with_completion(
            ws_started_at,
            last_api_activity_at,
            saw_api_activity,
            ws_completion_timeout_secs,
        )
        .ok_or_else(|| {
            OpenAIStreamFailure::FallbackToHttps(anyhow::anyhow!(
                "WebSocket stream timed out waiting for {} websocket activity ({}s; {})",
                websocket_activity_timeout_kind(saw_api_activity),
                if saw_api_activity {
                    ws_completion_timeout_secs
                } else {
                    WEBSOCKET_FIRST_EVENT_TIMEOUT_SECS
                },
                ws_stall_diagnostics(response_id.as_deref(), ws_started_at, last_api_activity_at),
            ))
        })?;
        let next_item = tokio::time::timeout(Duration::from_secs(timeout_secs), ws_stream.next())
            .await
            .map_err(|_| {
                OpenAIStreamFailure::FallbackToHttps(anyhow::anyhow!(
                    "WebSocket stream timed out waiting for {} websocket activity ({}s; {})",
                    websocket_activity_timeout_kind(saw_api_activity),
                    timeout_secs,
                    ws_stall_diagnostics(
                        response_id.as_deref(),
                        ws_started_at,
                        last_api_activity_at
                    ),
                ))
            })?;

        let Some(result) = next_item else {
            if saw_response_completed {
                break;
            }
            return Err(OpenAIStreamFailure::FallbackToHttps(anyhow::anyhow!(
                "WebSocket stream ended before response.completed"
            )));
        };

        match result {
            Ok(message) => match message {
                WsMessage::Text(text) => {
                    let text = text.to_string();
                    let classification = WebsocketEventClassification::parse(&text);
                    if opaque_ws_rejection_event(&classification, &mut response_started) {
                        return Err(OpenAIStreamFailure::OpaqueWsRejection);
                    }
                    if !logged_first_server_event {
                        emit_connection_phase(&tx, ConnectionPhase::Streaming).await;
                        jcode_base::logging::info(&format!(
                            "Fresh WS first server event after {}ms ({})",
                            ws_started_at.elapsed().as_millis(),
                            request_input_stats.log_fields(),
                        ));
                        logged_first_server_event = true;
                    }
                    if classification.is_fallback_notice(&text) {
                        return Err(OpenAIStreamFailure::websocket_control(
                            &text,
                            WEBSOCKET_FALLBACK_NOTICE,
                        ));
                    }

                    if let Some(value) = classification.value() {
                        observe_ws_response_output_event(value, &mut response_output);
                    }

                    // Extract response_id from response.created event
                    if response_id.is_none()
                        && let Some(val) = classification.value()
                        && val.get("type").and_then(|t| t.as_str()) == Some("response.created")
                        && let Some(id) = val
                            .get("response")
                            .and_then(|r| r.get("id"))
                            .and_then(|id| id.as_str())
                    {
                        response_id = Some(id.to_string());
                        jcode_base::logging::info(&format!(
                            "Fresh WS got response_id after {}ms: {} (will save for continuation; {})",
                            ws_started_at.elapsed().as_millis(),
                            id,
                            request_input_stats.log_fields(),
                        ));
                        if usage_exhausted {
                            jcode_base::logging::warn(&format!(
                                "OpenAI limit diag: fresh WS request accepted while the serving account's usage indicates exhausted usage=({usage_diag})"
                            ));
                        }
                    }

                    let mut made_api_activity = if saw_api_activity {
                        classification.is_activity()
                    } else {
                        classification.is_first_activity()
                    };
                    if let Some(mut event) = parse_openai_response_event(
                        &text,
                        &mut response_text,
                        &mut saw_thinking_delta,
                        &mut streaming_tool_calls,
                        &mut completed_tool_items,
                        &mut pending,
                    ) {
                        bind_requested_service_tier(&mut event, &requested_tier);
                        if is_stream_activity_event(&event) {
                            made_api_activity = true;
                        }
                        if matches!(event, StreamEvent::MessageEnd { .. }) {
                            saw_response_completed = true;
                        }
                        if let StreamEvent::Error {
                            message,
                            retry_after_secs,
                        } = &event
                        {
                            if let Some(model_name) = request_model.as_deref() {
                                maybe_record_runtime_model_unavailable_from_stream_error(
                                    &catalog_scope,
                                    model_name,
                                    message,
                                );
                            }
                            if is_retryable_error(&message.to_lowercase()) {
                                return Err(OpenAIStreamFailure::stream_error(
                                    message,
                                    *retry_after_secs,
                                ));
                            }
                            // A failed response never sends response.completed,
                            // and the server may keep the socket open (usage
                            // limits do). Forward once and drop the socket.
                            send_best_effort(&tx, Ok(event)).await;
                            return Ok(());
                        }
                        usage_recorder.observe_and_send(&event, &tx).await;
                        if tx.send(Ok(event)).await.is_err() {
                            log_openai_stream_lifecycle(
                                jcode_base::logging::LogLevel::Warn,
                                "consumer_dropped",
                                vec![
                                    ("model", request_model_label.clone()),
                                    ("transport", "websocket".to_string()),
                                    (
                                        "elapsed_ms",
                                        stream_started_at.elapsed().as_millis().to_string(),
                                    ),
                                ],
                            );
                            return Ok(());
                        }
                    }
                    while let Some(mut event) = pending.pop_front() {
                        bind_requested_service_tier(&mut event, &requested_tier);
                        if is_stream_activity_event(&event) {
                            made_api_activity = true;
                        }
                        if let StreamEvent::Error {
                            message,
                            retry_after_secs,
                        } = &event
                        {
                            if let Some(model_name) = request_model.as_deref() {
                                maybe_record_runtime_model_unavailable_from_stream_error(
                                    &catalog_scope,
                                    model_name,
                                    message,
                                );
                            }
                            if is_retryable_error(&message.to_lowercase()) {
                                return Err(OpenAIStreamFailure::stream_error(
                                    message,
                                    *retry_after_secs,
                                ));
                            }
                            send_best_effort(&tx, Ok(event)).await;
                            return Ok(());
                        }
                        if matches!(event, StreamEvent::MessageEnd { .. }) {
                            saw_response_completed = true;
                        }
                        usage_recorder.observe_and_send(&event, &tx).await;
                        if tx.send(Ok(event)).await.is_err() {
                            log_openai_stream_lifecycle(
                                jcode_base::logging::LogLevel::Warn,
                                "consumer_dropped",
                                vec![
                                    ("model", request_model_label.clone()),
                                    ("transport", "websocket".to_string()),
                                    (
                                        "elapsed_ms",
                                        stream_started_at.elapsed().as_millis().to_string(),
                                    ),
                                ],
                            );
                            return Ok(());
                        }
                    }
                    if made_api_activity {
                        saw_api_activity = true;
                        last_api_activity_at = Instant::now();
                    }
                    if saw_response_completed {
                        break;
                    }
                }
                WsMessage::Ping(payload) => {
                    send_websocket_frame(
                        &mut ws_stream,
                        WsMessage::Pong(payload),
                        Duration::from_millis(WEBSOCKET_PERSISTENT_HEALTHCHECK_TIMEOUT_MS),
                    )
                    .await
                    .map_err(|err| OpenAIStreamFailure::Other(anyhow::anyhow!(err)))?;
                }
                WsMessage::Close(frame) => {
                    if saw_response_completed {
                        break;
                    }
                    let reason = frame.as_ref().map_or("", |frame| frame.reason.as_ref());
                    return Err(OpenAIStreamFailure::websocket_control(
                        reason,
                        "WebSocket stream closed before response.completed",
                    ));
                }
                WsMessage::Binary(_) => {
                    return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
                        "Unexpected binary websocket event"
                    )));
                }
                WsMessage::Pong(_) => {}
                _ => {}
            },
            Err(err) => {
                return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
                    "Stream error: {}",
                    err
                )));
            }
        }
    }

    // Save the WebSocket connection and response_id for reuse on next turn
    if let Some(resp_id) = response_id {
        let mut guard = persistent_ws.lock().await;
        jcode_base::logging::info(&format!(
            "Saving persistent WS connection after {}ms (response_id={}, {})",
            ws_started_at.elapsed().as_millis(),
            resp_id,
            request_input_stats.log_fields(),
        ));
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "fresh_ws_stream_complete_saved",
            vec![
                ("model", request_model_label.clone()),
                ("transport", "websocket".to_string()),
                (
                    "elapsed_ms",
                    stream_started_at.elapsed().as_millis().to_string(),
                ),
                ("response_id_present", "true".to_string()),
            ],
        );
        *guard = Some(PersistentWsState {
            cache_key,
            ws_stream,
            identity,
            last_response_id: resp_id,
            connected_at,
            last_activity_at: Instant::now(),
            last_response_completed_at: Instant::now(),
            message_count: 1,
            last_input_item_count: input_item_count,
            last_input_item_hashes: input_item_hashes,
            last_response_output: response_output,
        });
        drop(guard);
        spawn_persistent_ws_keepalive(
            Arc::downgrade(&persistent_ws),
            connected_at,
            request_model_label.clone(),
        );
    } else {
        jcode_base::logging::info(
            "No response_id captured from WS stream; connection not saved for reuse",
        );
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Warn,
            "fresh_ws_stream_complete_not_saved",
            vec![
                ("model", request_model_label),
                ("transport", "websocket".to_string()),
                (
                    "elapsed_ms",
                    stream_started_at.elapsed().as_millis().to_string(),
                ),
                ("reason", "missing_response_id".to_string()),
            ],
        );
    }

    Ok(())
}
