// Purpose: Build a canonical request, adopt a compatible prewarm and try continuation before starting a fresh attempt.
// Invariants: Count the serialized input after budget shaping. Complete token rotation despite receiver closure and roll back partial output before replay.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/native_web_search.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_retry_diagnostics.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/http_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai-runtime/src/transport_scope.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// └── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
use super::*;
use crate::response_request::canonical_request_fields;

impl OpenAIProvider {
    pub(super) async fn start_completion(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        system: &str,
    ) -> Result<EventStream> {
        self.sync_credentials().await?;
        let selected_model = self.current_model();
        if is_chatgpt_web_model(&selected_model) {
            let messages = jcode_base::message::video::for_provider(messages, self)?;
            let effort = self.effective_reasoning_effort();
            let effort = self.api_reasoning_effort(effort.as_deref());
            return Arc::clone(&self.chatgpt_web)
                .complete(&messages, tools, system, &selected_model, effort.as_deref())
                .await;
        }

        let (mut request, mut persistent_fallback) =
            self.response_request(messages, tools, system).await;
        let is_chatgpt_mode = Self::is_chatgpt_mode(&*self.credentials.read().await);
        let video = video::Turn::attach(&mut request, messages, is_chatgpt_mode, false)?;
        let input = request["input"]
            .as_array()
            .context("OpenAI request input is not an array")?;
        // The builder can prepend a developer item. The continuation cursor
        // must count the same wire items that are hashed for prefix checks.
        let input_item_count = input.len();
        let model_id = openai_request_model(&request);

        // --- Persistent WebSocket continuation path ---
        // Try to reuse an existing WebSocket connection with previous_response_id
        // to send only incremental input items instead of the full conversation.
        let persistent_ws = Arc::clone(&self.persistent_ws);
        let transport_mode_snapshot = if video.is_some() {
            // Native video uses stateless output replay. Never send unsampled
            // Codex references or partial continuations to a warmed socket.
            OpenAITransportMode::HTTPS
        } else {
            self.transport_mode
                .try_read()
                .map(|g| *g)
                .unwrap_or(OpenAITransportMode::HTTPS)
                .for_request(&request)
        };
        let use_websocket_transport = match transport_mode_snapshot {
            OpenAITransportMode::HTTPS => false,
            OpenAITransportMode::WebSocket => true,
            OpenAITransportMode::Auto => Self::should_prefer_websocket(&model_id),
        };
        if use_websocket_transport {
            // A later HTTPS fallback may follow a live WebSocket response.
            persistent_fallback = None;
            let warmed = transport_scope::with_api_base(self.api_base.clone(), async {
                self.prewarm
                    .take_ready(&request, &*self.credentials.read().await)
            })
            .await;
            if let Some(state) = warmed {
                let mut guard = persistent_ws.lock().await;
                if guard.is_none() {
                    let connected_at = state.connected_at;
                    *guard = Some(state);
                    drop(guard);
                    spawn_persistent_ws_keepalive(
                        Arc::downgrade(&persistent_ws),
                        connected_at,
                        model_id.clone(),
                    );
                }
            }
        } else {
            self.prewarm.clear();
        }
        let empty_tools = serde_json::json!([]);
        let request_tools = request.get("tools").unwrap_or(&empty_tools);
        let request_instructions = request.get("instructions");
        let request_tool_count = request_tools
            .as_array()
            .map(|tools| tools.len())
            .unwrap_or(tools.len());
        let canonical_fields = canonical_request_fields(&request);
        let prompt_cache_key_hash = request
            .get("prompt_cache_key")
            .map(jcode_provider_core::fingerprint::stable_hash_json);
        let wire_input = jcode_provider_core::fingerprint::log_provider_canonical_input_fields(
            "openai",
            &model_id,
            "openai_responses_full",
            &canonical_fields,
            input,
            request_instructions,
            Some(request_tools),
            Some(request_tool_count),
            &[
                (
                    "transport_mode",
                    transport_mode_snapshot.as_str().to_string(),
                ),
                ("websocket_preferred", use_websocket_transport.to_string()),
                ("input_item_count", input_item_count.to_string()),
                ("chatgpt_mode", is_chatgpt_mode.to_string()),
                ("request_kind", "full".to_string()),
                ("cache_namespace", "full_request".to_string()),
                (
                    "prompt_cache_key_present",
                    request.get("prompt_cache_key").is_some().to_string(),
                ),
                (
                    "prompt_cache_key_hash",
                    format!("{:?}", prompt_cache_key_hash),
                ),
                (
                    "prompt_cache_retention",
                    request
                        .get("prompt_cache_retention")
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "null".to_string()),
                ),
                (
                    "service_tier",
                    request
                        .get("service_tier")
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "null".to_string()),
                ),
            ],
        );
        let usage_diag = match self.credentials.try_read() {
            Ok(credentials) => openai_stream_runtime::serving_account_diag(&credentials).0,
            Err(_) => "account=unknown (credentials busy)".to_string(),
        };
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "request_start",
            vec![
                ("model", model_id.clone()),
                (
                    "transport_mode",
                    transport_mode_snapshot.as_str().to_string(),
                ),
                ("websocket_preferred", use_websocket_transport.to_string()),
                ("input_item_count", input_item_count.to_string()),
                ("tool_count", request_tool_count.to_string()),
                ("chatgpt_mode", is_chatgpt_mode.to_string()),
                ("request_kind", "full".to_string()),
                (
                    "prompt_cache_key_present",
                    request.get("prompt_cache_key").is_some().to_string(),
                ),
                (
                    "prompt_cache_key_hash",
                    format!("{:?}", prompt_cache_key_hash),
                ),
                (
                    "prompt_cache_retention",
                    request
                        .get("prompt_cache_retention")
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "null".to_string()),
                ),
                (
                    "service_tier",
                    request
                        .get("service_tier")
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "null".to_string()),
                ),
            ],
        );
        jcode_base::logging::info(&format!(
            "OpenAI limit diag: request start model={} transport_mode={} websocket_preferred={} usage=({}) provider=({})",
            model_id,
            transport_mode_snapshot.as_str(),
            use_websocket_transport,
            usage_diag,
            self.diagnostic_state_summary()
        ));

        let (tx, rx) = mpsc::channel::<Result<StreamEvent>>(100);

        let credentials = Arc::clone(&self.credentials);
        let account_pin = self.account_pin.clone();
        let transport_mode = transport_mode_snapshot;
        let websocket_cooldowns = Arc::clone(&self.websocket_cooldowns);
        let websocket_failure_streaks = Arc::clone(&self.websocket_failure_streaks);
        let model_for_transport = model_id.clone();
        let client = self.client.clone();
        let api_base = self.api_base.clone();
        let panic_tx = tx.clone();

        tokio::spawn(async move {
            let stream_task = async move {
                let Some(input) = request["input"].as_array() else {
                    if tx
                        .send(Err(anyhow::anyhow!("OpenAI request input is not an array")))
                        .await
                        .is_err()
                    {
                        jcode_base::logging::debug(
                            "OpenAI stream consumer closed before request validation error could be delivered",
                        );
                    }
                    return;
                };
                // Video turns rewrite input across sampling rounds. Do not use
                // the pre-sampling request as positive prefix evidence.
                if video.is_none()
                    && tx
                        .send(Ok(StreamEvent::CacheObservation(CacheObservation::Input(
                            wire_input,
                        ))))
                        .await
                        .is_err()
                {
                    return;
                }
                let mut retry_diagnostics =
                    openai_retry_diagnostics::OpenAIRetryDiagnostics::default();
                // Attempt persistent WebSocket continuation first
                if use_websocket_transport {
                    // Track output: a continuation that streams partial output
                    // and then fails falls through to a fresh-connection replay
                    // from the top, which must roll the partial output back.
                    let (attempt_tx, attempt_guard) =
                        jcode_provider_core::attempt_tracker::track_attempt_output(tx.clone());
                    let continuation_result = while_consumer_open(
                        &tx,
                        try_persistent_ws_continuation(
                            &persistent_ws,
                            &credentials,
                            &request,
                            input,
                            input_item_count,
                            &attempt_tx,
                        ),
                    )
                    .await;
                    let Some(continuation_result) = continuation_result else {
                        return;
                    };
                    drop(attempt_tx);
                    let failure = match &continuation_result {
                        PersistentWsResult::Failed(message) => Some(message.as_str()),
                        PersistentWsResult::OpaqueWsRejection => Some("WebSocket request rejected"),
                        PersistentWsResult::NotAvailable => {
                            Some("WebSocket continuation unavailable")
                        }
                        PersistentWsResult::Success | PersistentWsResult::TerminalError => None,
                    };
                    let Some(saw_output) = attempt_guard.finish_checked(&tx, failure).await else {
                        return;
                    };

                    match continuation_result {
                        PersistentWsResult::OpaqueWsRejection => {
                            note_socket_reset(&tx, WebSocketReset::ReuseFailed).await;
                            recover_opaque_ws_rejection(
                                Arc::clone(&credentials),
                                account_pin.clone(),
                                &request,
                                &tx,
                            )
                            .await;
                            return;
                        }
                        PersistentWsResult::TerminalError => return,
                        PersistentWsResult::Success => {
                            log_openai_stream_lifecycle(
                                jcode_base::logging::LogLevel::Info,
                                "persistent_reuse_success",
                                vec![
                                    ("model", model_for_transport.clone()),
                                    ("transport", "websocket".to_string()),
                                ],
                            );
                            record_websocket_success(
                                &websocket_cooldowns,
                                &websocket_failure_streaks,
                                &model_for_transport,
                            )
                            .await;
                            return;
                        }
                        PersistentWsResult::NotAvailable => {
                            log_openai_stream_lifecycle(
                                jcode_base::logging::LogLevel::Info,
                                "persistent_reuse_unavailable",
                                vec![
                                    ("model", model_for_transport.clone()),
                                    ("transport", "websocket".to_string()),
                                ],
                            );
                            jcode_base::logging::info(
                                "No persistent WS connection available; using fresh connection",
                            );
                        }
                        PersistentWsResult::Failed(err) => {
                            log_openai_stream_lifecycle(
                                jcode_base::logging::LogLevel::Warn,
                                "persistent_reuse_failed",
                                vec![
                                    ("model", model_for_transport.clone()),
                                    ("transport", "websocket".to_string()),
                                    ("error", err.clone()),
                                ],
                            );
                            jcode_base::logging::warn(&format!(
                                "Persistent WS continuation failed: {}; using fresh connection",
                                err
                            ));
                            if saw_output {
                                // The failed continuation already streamed
                                // partial output; the fresh connection below
                                // replays the response from the top, so roll
                                // the partial output back on the consumer.
                                send_best_effort(
                                    &tx,
                                    Ok(StreamEvent::RetryRollback {
                                        attempt: 1,
                                        max: MAX_RETRIES,
                                    }),
                                )
                                .await;
                            }
                            note_socket_reset(&tx, WebSocketReset::ReuseFailed).await;
                            if let Some(notice) = retry_diagnostics.record(&err) {
                                emit_status_detail(&tx, notice).await;
                            }
                        }
                    }
                }

                StreamTask {
                    client,
                    credentials,
                    account_pin,
                    transport_mode,
                    websocket_cooldowns,
                    websocket_failure_streaks,
                    model_for_transport,
                    persistent_ws,
                    request,
                    input_item_count,
                    video,
                    persistent_fallback,
                    tx,
                }
                .run_fresh(retry_diagnostics)
                .await;
            };

            // Transport waits observe consumer closure. Do not cancel this
            // entire future: an OAuth refresh must finish its rotated-token
            // persistence and in-memory commit even if its consumer leaves.
            let result = AssertUnwindSafe(transport_scope::with_api_base(api_base, stream_task))
                .catch_unwind()
                .await;

            if let Err(panic_payload) = result {
                let msg = if let Some(text) = panic_payload.downcast_ref::<&str>() {
                    (*text).to_string()
                } else if let Some(text) = panic_payload.downcast_ref::<String>() {
                    text.clone()
                } else {
                    "unknown panic".to_string()
                };
                jcode_base::logging::error(&format!(
                    "OpenAI provider stream task panicked: {}",
                    msg
                ));
                send_best_effort(
                    &panic_tx,
                    Err(anyhow::anyhow!(
                        "OpenAI provider stream task panicked: {}",
                        msg
                    )),
                )
                .await;
            }
        });

        Ok(Box::pin(ReceiverStream::new(rx)))
    }
}
