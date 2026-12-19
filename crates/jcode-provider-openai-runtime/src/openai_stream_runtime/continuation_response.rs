// Purpose: Consume persistent WebSocket events and commit the next continuation cursor.
// Invariants: Advance the chain only after completion with a response ID. A disconnected consumer leaves recovery responsible for the socket.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/stream.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_timeout.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_cancel_recovery.rs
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
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// └── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
use super::*;

pub(super) struct PendingContinuation {
    pub(super) request_model: String,
    pub(super) requested_tier: Option<String>,
    pub(super) input_item_count: usize,
    pub(super) input_item_hashes: Vec<u64>,
    pub(super) incremental_stats: WsInputStats,
    pub(super) usage_diag: String,
    pub(super) usage_exhausted: bool,
    pub(super) usage_recorder: OAuthUsageRecorder,
    pub(super) continuation_request: Value,
}

impl PendingContinuation {
    pub(super) async fn receive(
        self,
        guard: &mut Option<PersistentWsState>,
        tx: &mpsc::Sender<Result<StreamEvent>>,
        recovery_phase: &mut RecoveryPhase,
    ) -> PersistentWsResult {
        let Self {
            request_model,
            requested_tier,
            input_item_count,
            input_item_hashes,
            incremental_stats,
            usage_diag,
            usage_exhausted,
            mut usage_recorder,
            continuation_request,
        } = self;
        let Some(state) = guard.as_mut() else {
            return PersistentWsResult::Failed("persistent WS missing after send".into());
        };
        // Stream the response, extracting the new response_id
        let mut saw_text_delta = false;
        let mut saw_thinking_delta = false;
        let mut streaming_tool_calls = HashMap::new();
        let mut completed_tool_items = HashSet::new();
        let mut saw_response_completed = false;
        let mut consumer_dropped = false;
        let mut pending: VecDeque<StreamEvent> = VecDeque::new();
        let mut new_response_id: Option<String> = None;
        let mut response_output = Vec::new();
        let stream_started = Instant::now();
        let mut last_api_activity_at = stream_started;
        let mut saw_api_activity = false;
        let mut logged_first_server_event = false;
        let mut response_started = false;
        let ws_completion_timeout_secs =
            effective_ws_completion_timeout_secs(&continuation_request);
        // The frame has been sent and timeout policy is now owned. Keep the retry
        // owner's original request, not these transformed wire-only copies, while
        // waiting for a potentially long response.
        drop(continuation_request);

        loop {
            // Only inactivity ends the stream. A wall-clock cap here used to kill
            // healthy long responses (large tool-call arguments, long answers)
            // after five minutes and replay them from scratch (issue #1759).
            let timeout_secs = match websocket_next_activity_timeout_secs_with_completion(
                stream_started,
                last_api_activity_at,
                saw_api_activity,
                ws_completion_timeout_secs,
            ) {
                Some(timeout_secs) => timeout_secs,
                None => {
                    return PersistentWsResult::Failed(format!(
                        "timed out waiting for {} websocket activity on persistent WS ({}s; {})",
                        websocket_activity_timeout_kind(saw_api_activity),
                        if saw_api_activity {
                            ws_completion_timeout_secs
                        } else {
                            WEBSOCKET_FIRST_EVENT_TIMEOUT_SECS
                        },
                        ws_stall_diagnostics(
                            new_response_id.as_deref(),
                            stream_started,
                            last_api_activity_at
                        ),
                    ));
                }
            };
            let next_item = match tokio::time::timeout(
                Duration::from_secs(timeout_secs),
                state.ws_stream.next(),
            )
            .await
            {
                Ok(item) => item,
                Err(_) => {
                    return PersistentWsResult::Failed(format!(
                        "timed out waiting for {} websocket activity on persistent WS ({}s; {})",
                        websocket_activity_timeout_kind(saw_api_activity),
                        timeout_secs,
                        ws_stall_diagnostics(
                            new_response_id.as_deref(),
                            stream_started,
                            last_api_activity_at
                        ),
                    ));
                }
            };

            let Some(result) = next_item else {
                if saw_response_completed {
                    break;
                }
                return PersistentWsResult::Failed(
                    "persistent WS stream ended before response.completed".to_string(),
                );
            };

            match result {
                Ok(WsMessage::Text(text)) => {
                    let text = text.to_string();
                    let classification = WebsocketEventClassification::parse(&text);
                    if classification.kind() == Some("response.completed") {
                        *recovery_phase = RecoveryPhase::Completed;
                    }
                    if opaque_ws_rejection_event(&classification, &mut response_started) {
                        return PersistentWsResult::OpaqueWsRejection;
                    }
                    if !logged_first_server_event {
                        emit_connection_phase(tx, jcode_message_types::ConnectionPhase::Streaming)
                            .await;
                        jcode_base::logging::info(&format!(
                            "Persistent WS first server event after {}ms ({})",
                            stream_started.elapsed().as_millis(),
                            incremental_stats.log_fields(),
                        ));
                        logged_first_server_event = true;
                    }
                    if classification.is_fallback_notice(&text) {
                        return PersistentWsResult::Failed("server requested fallback".to_string());
                    }

                    let mut made_api_activity = if saw_api_activity {
                        classification.is_activity()
                    } else {
                        classification.is_first_activity()
                    };

                    if let Some(value) = classification.value() {
                        observe_ws_response_output_event(value, &mut response_output);
                    }

                    // Extract response_id from response.created event
                    if new_response_id.is_none()
                        && let Some(val) = classification.value()
                        && val.get("type").and_then(|t| t.as_str()) == Some("response.created")
                        && let Some(id) = val
                            .get("response")
                            .and_then(|r| r.get("id"))
                            .and_then(|id| id.as_str())
                    {
                        new_response_id = Some(id.to_string());
                        jcode_base::logging::info(&format!(
                            "Persistent WS got new response_id after {}ms: {} ({})",
                            stream_started.elapsed().as_millis(),
                            id,
                            incremental_stats.log_fields(),
                        ));
                        if usage_exhausted {
                            jcode_base::logging::warn(&format!(
                                "OpenAI limit diag: persistent WS reuse accepted request while the serving account's usage indicates exhausted usage=({}) state=({})",
                                usage_diag,
                                state.diag_snapshot().log_fields()
                            ));
                        }
                    }

                    if let Some(mut event) = parse_openai_response_event(
                        &text,
                        &mut saw_text_delta,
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
                        if let StreamEvent::Error { ref message, .. } = event {
                            let lower = message.to_lowercase();
                            if is_retryable_error(&lower)
                                || lower.contains("previous_response_not_found")
                                || lower.contains("no tool output found for function call")
                            {
                                return PersistentWsResult::Failed(format!(
                                    "stream error: {}",
                                    message
                                ));
                            }
                            // A failed response will not send response.completed.
                            // Forward once and stop, even if the server keeps the
                            // socket open or the consumer retains its stream.
                            send_best_effort(tx, Ok(event)).await;
                            return PersistentWsResult::TerminalError;
                        }
                        usage_recorder.observe(&event).await;
                        if tx.send(Ok(event)).await.is_err() {
                            consumer_dropped = true;
                            break;
                        }
                    }
                    while let Some(mut event) = pending.pop_front() {
                        bind_requested_service_tier(&mut event, &requested_tier);
                        if let StreamEvent::Error { ref message, .. } = event {
                            let lower = message.to_lowercase();
                            if is_retryable_error(&lower)
                                || lower.contains("previous_response_not_found")
                                || lower.contains("no tool output found for function call")
                            {
                                return PersistentWsResult::Failed(format!(
                                    "stream error: {}",
                                    message
                                ));
                            }
                            send_best_effort(tx, Ok(event)).await;
                            return PersistentWsResult::TerminalError;
                        }
                        if is_stream_activity_event(&event) {
                            made_api_activity = true;
                        }
                        if matches!(event, StreamEvent::MessageEnd { .. }) {
                            saw_response_completed = true;
                        }
                        usage_recorder.observe(&event).await;
                        if tx.send(Ok(event)).await.is_err() {
                            consumer_dropped = true;
                            break;
                        }
                    }
                    if consumer_dropped {
                        break;
                    }
                    if made_api_activity {
                        saw_api_activity = true;
                        let now = Instant::now();
                        last_api_activity_at = now;
                        state.last_activity_at = now;
                    }
                    if saw_response_completed {
                        break;
                    }
                }
                Ok(WsMessage::Ping(payload)) => {
                    if let Err(error) = send_websocket_frame(
                        &mut state.ws_stream,
                        WsMessage::Pong(payload),
                        Duration::from_millis(WEBSOCKET_PERSISTENT_HEALTHCHECK_TIMEOUT_MS),
                    )
                    .await
                    {
                        return PersistentWsResult::Failed(format!("pong send error: {error}"));
                    }
                    state.last_activity_at = Instant::now();
                }
                Ok(WsMessage::Close(_)) => {
                    if saw_response_completed {
                        break;
                    }
                    return PersistentWsResult::Failed("server closed connection".to_string());
                }
                Ok(WsMessage::Pong(_)) | Ok(_) => {}
                Err(e) => {
                    return PersistentWsResult::Failed(format!("ws error: {}", e));
                }
            }
        }

        // A soft interrupt may leave unseen tool calls, even when completion has
        // already arrived. The owner will bounded-drain if needed and preserve only
        // the transport, never this response's implicit continuation context.
        if consumer_dropped || !saw_response_completed {
            jcode_base::logging::info(
                "Persistent WS consumer dropped; recovering transport without response chain",
            );
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Info,
                "persistent_state_reset",
                vec![
                    ("model", request_model),
                    (
                        "reason",
                        "consumer_dropped_response_chain_discarded".to_string(),
                    ),
                    ("consumer_dropped", consumer_dropped.to_string()),
                ],
            );
            return PersistentWsResult::Success;
        }

        // Update persistent state for next turn
        if let Some(resp_id) = new_response_id {
            state.last_response_id = resp_id;
            state.last_input_item_count = input_item_count;
            state.last_input_item_hashes = input_item_hashes;
            state.last_response_output = response_output;
            state.message_count += 1;
            state.last_activity_at = Instant::now();
            state.last_response_completed_at = Instant::now();
            jcode_base::logging::info(&format!(
                "Persistent WS continuation success after {}ms (chain length: {}, {})",
                stream_started.elapsed().as_millis(),
                state.message_count,
                incremental_stats.log_fields(),
            ));
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Info,
                "persistent_reuse_stream_complete",
                vec![
                    ("model", request_model),
                    ("transport", "websocket".to_string()),
                    ("chain_length", state.message_count.to_string()),
                    (
                        "elapsed_ms",
                        stream_started.elapsed().as_millis().to_string(),
                    ),
                ],
            );
            *recovery_phase = RecoveryPhase::Idle;
            PersistentWsResult::Success
        } else {
            // Got response but no response_id - can't chain further
            jcode_base::logging::warn("Persistent WS: no response_id in response; breaking chain");
            *guard = None;
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Warn,
                "persistent_state_reset",
                vec![
                    ("model", request_model),
                    ("reason", "missing_response_id".to_string()),
                    (
                        "elapsed_ms",
                        stream_started.elapsed().as_millis().to_string(),
                    ),
                ],
            );
            PersistentWsResult::Success
        }
    }
}
