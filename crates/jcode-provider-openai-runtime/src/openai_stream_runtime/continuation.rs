// Purpose: Validate the socket and input prefix under the continuation lease, then send a delta or an independent full replay.
// Invariants: Recheck credential identity through frame flush. Keep recovery ownership under the same lock until invalidation or handback.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_diagnostics.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_timeout.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_ws_cancel_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_idle_policy.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-tungstenite [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cache_affinity.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cancelled_replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/opaque_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_terminal.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/socket_identity.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/terminal_recovery.rs
use super::*;

use super::continuation_response::PendingContinuation;
use super::replay::{persistent_ws_delta_request, persistent_ws_full_replay_request};

/// Try to continue a conversation on an existing persistent WebSocket connection
/// using `previous_response_id` to send only incremental input. A socket drained
/// after cancellation has no response id and receives a full, independent replay.
pub(crate) async fn try_persistent_ws_continuation(
    persistent_ws: &Arc<Mutex<Option<PersistentWsState>>>,
    credentials: &Arc<RwLock<CodexCredentials>>,
    request: &Value,
    input: &[Value],
    input_item_count: usize,
    tx: &mpsc::Sender<Result<StreamEvent>>,
) -> PersistentWsResult {
    let mut guard = Arc::clone(persistent_ws).lock_owned().await;
    let mut attempt = RecoverableAttempt {
        state: guard.take(),
        phase: RecoveryPhase::Idle,
        slot: Some(guard),
    };
    let result = continue_persistent_ws_locked(
        &mut attempt.state,
        credentials,
        request,
        input,
        input_item_count,
        tx,
        &mut attempt.phase,
    )
    .await;
    // Invalidate under the same lock that protected the attempt. Clearing in
    // the caller after unlocking lets a queued request reuse the failed chain
    // and can later erase a replacement connection belonging to another turn.
    if matches!(
        result,
        PersistentWsResult::Failed(_)
            | PersistentWsResult::TerminalError
            | PersistentWsResult::OpaqueWsRejection
    ) {
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Warn,
            "persistent_state_reset",
            vec![
                ("model", openai_request_model(request)),
                ("reason", "persistent_reuse_failed".to_string()),
            ],
        );
        attempt.phase = RecoveryPhase::Idle;
    } else if attempt.phase == RecoveryPhase::Idle {
        if let Some(slot) = attempt.slot.as_mut() {
            **slot = attempt.state.take();
        } else {
            jcode_base::logging::warn(
                "Persistent WebSocket lease unavailable, discarding completed transport state",
            );
        }
    }
    result
}

async fn continue_persistent_ws_locked(
    guard: &mut Option<PersistentWsState>,
    credentials: &Arc<RwLock<CodexCredentials>>,
    request: &Value,
    input: &[Value],
    input_item_count: usize,
    tx: &mpsc::Sender<Result<StreamEvent>>,
    recovery_phase: &mut RecoveryPhase,
) -> PersistentWsResult {
    let request_model = openai_request_model(request);
    let state = match guard.as_mut() {
        Some(s) => s,
        None => {
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Info,
                "persistent_reuse_unavailable_detail",
                vec![
                    ("model", request_model.clone()),
                    ("reason", "no_state".to_string()),
                ],
            );
            return PersistentWsResult::NotAvailable;
        }
    };

    if state.identity
        != openai_websocket_prewarm::prewarm_identity(
            &*credentials.read().await,
            request.get("model").and_then(Value::as_str),
            request.get("service_tier").and_then(Value::as_str),
        )
    {
        *guard = None;
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "persistent_state_reset",
            vec![
                ("model", request_model.clone()),
                ("reason", "handshake_identity_changed".to_string()),
            ],
        );
        return reset_socket(tx, WebSocketReset::IdentityChanged).await;
    }

    if state.cache_key.as_deref() != request.get("prompt_cache_key").and_then(Value::as_str) {
        *guard = None;
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "persistent_state_reset",
            vec![
                ("model", request_model.clone()),
                ("reason", "cache_session_changed".to_string()),
            ],
        );
        return reset_socket(tx, WebSocketReset::CacheKeyChanged).await;
    }

    // Check connection age - reconnect before the 60-min server limit
    if state.connected_at.elapsed() >= Duration::from_secs(WEBSOCKET_PERSISTENT_MAX_AGE_SECS) {
        jcode_base::logging::info("Persistent WS connection too old; forcing reconnect");
        *guard = None;
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "persistent_state_reset",
            vec![
                ("model", request_model.clone()),
                ("reason", "max_age".to_string()),
                (
                    "max_age_secs",
                    WEBSOCKET_PERSISTENT_MAX_AGE_SECS.to_string(),
                ),
            ],
        );
        return reset_socket(tx, WebSocketReset::MaxAge).await;
    }

    if persistent_ws_idle_needs_healthcheck(state.last_activity_at.elapsed()) {
        emit_status_detail(tx, "checking websocket").await;
    }

    match ensure_persistent_ws_is_healthy(state, true).await {
        Ok(PersistentWsHealth::Healthy) => {}
        Ok(PersistentWsHealth::Reconnect {
            reset_reason,
            detail,
        }) => {
            jcode_base::logging::info(&format!(
                "Persistent WS healthcheck requested reconnect before reuse: {}",
                detail
            ));
            *guard = None;
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Info,
                "persistent_state_reset",
                vec![
                    ("model", request_model.clone()),
                    ("reason", reset_reason.to_string()),
                    ("source", "request_reuse".to_string()),
                    ("detail", detail),
                ],
            );
            return reset_socket(tx, WebSocketReset::HealthCheck).await;
        }
        Err(err) => {
            jcode_base::logging::warn(&format!(
                "Persistent WS healthcheck failed: {}; forcing reconnect",
                err
            ));
            *guard = None;
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Warn,
                "persistent_state_reset",
                vec![
                    ("model", request_model.clone()),
                    ("reason", "healthcheck_failed".to_string()),
                    ("source", "request_reuse".to_string()),
                    ("error", err.to_string()),
                ],
            );
            return reset_socket(tx, WebSocketReset::HealthCheck).await;
        }
    }

    // The input array must be strictly growing for continuation to make sense.
    // If the input_item_count is less than or equal to last time, the conversation
    // was reset (e.g., after compaction) - we need a fresh connection.
    let full_replay = state.last_response_id.is_empty()
        || has_unanswered_tool_calls(&state.last_response_output, input);
    if !full_replay && input_item_count <= state.last_input_item_count {
        let last_input_item_count = state.last_input_item_count;
        jcode_base::logging::info(&format!(
            "Input items didn't grow ({} <= {}); conversation may have been compacted, reconnecting",
            input_item_count, last_input_item_count
        ));
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "persistent_state_reset",
            vec![
                ("model", request_model.clone()),
                ("reason", "input_not_growing".to_string()),
                ("input_item_count", input_item_count.to_string()),
                ("last_input_item_count", last_input_item_count.to_string()),
            ],
        );
        *guard = None;
        return reset_socket(tx, WebSocketReset::InputNotGrowing).await;
    }

    // Canonicalization can move a new tool output before the old cursor, even
    // when the input grows. Slicing by count would silently omit that output.
    // Replay the full normalized history unless the prior input is unchanged.
    let input_item_hashes = persistent_ws_input_item_hashes(input);
    let cursor_missing = state.last_input_item_hashes.len() != state.last_input_item_count;
    if !full_replay
        && (cursor_missing || !input_item_hashes.starts_with(&state.last_input_item_hashes))
    {
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "persistent_state_reset",
            vec![
                ("model", request_model.clone()),
                (
                    "reason",
                    if cursor_missing {
                        "missing_input_cursor"
                    } else {
                        "input_prefix_changed"
                    }
                    .to_string(),
                ),
                ("input_item_count", input_item_count.to_string()),
                (
                    "last_input_item_count",
                    state.last_input_item_count.to_string(),
                ),
            ],
        );
        *guard = None;
        let reason = if cursor_missing {
            WebSocketReset::MissingCursor
        } else {
            WebSocketReset::PrefixChanged
        };
        return reset_socket(tx, reason).await;
    }

    // Compute incremental items: everything after the last_input_item_count.
    //
    // When continuing with `previous_response_id`, OpenAI already has every
    // output item produced by that previous response, including native
    // reasoning store items (`rs_...`). Replaying those items in the next delta
    // makes the API reject the request with "Duplicate item found with id
    // rs_...". The full input still needs reasoning items for fresh requests,
    // but deltas must only contain genuinely new client-side input/tool
    // callbacks.
    let (incremental_items, skipped_output_items) = if full_replay {
        (std::borrow::Cow::Borrowed(input), 0)
    } else if state.message_count == 0 {
        // A generate:false warmup has no model output in its context. Preserve
        // all history (including encrypted reasoning) for its first generation.
        (std::borrow::Cow::Owned(input.to_vec()), 0)
    } else {
        let (items, skipped) = persistent_ws_incremental_items(
            input,
            state.last_input_item_count,
            &state.last_response_output,
        );
        (std::borrow::Cow::Owned(items), skipped)
    };
    if skipped_output_items > 0 {
        jcode_base::logging::info(&format!(
            "Skipped {} prior response output item(s) in persistent WS continuation delta",
            skipped_output_items
        ));
    }
    if incremental_items.is_empty() {
        jcode_base::logging::info("No incremental items to send; need fresh request");
        *guard = None;
        log_openai_stream_lifecycle(
            jcode_base::logging::LogLevel::Info,
            "persistent_state_reset",
            vec![
                ("model", request_model.clone()),
                ("reason", "empty_incremental_items".to_string()),
            ],
        );
        return reset_socket(tx, WebSocketReset::EmptyDelta).await;
    }

    let requested_tier = request
        .get("service_tier")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let incremental_stats = summarize_ws_input(&incremental_items);
    if state.message_count > 0 && incremental_stats.function_call_items > 0 {
        log_ws_replayed_calls(&incremental_items, &state.last_response_output);
    }
    let previous_response_id = if full_replay {
        String::new()
    } else {
        state.last_response_id.clone()
    };
    let (usage_diag, usage_exhausted) = serving_account_diag(&*credentials.read().await);

    replay::log_reuse_start(
        request,
        state,
        input_item_count,
        incremental_stats,
        &previous_response_id,
        full_replay,
        &usage_diag,
    );

    let continuation_request = if full_replay {
        // A drained cancelled response may contain unseen tool calls. Reuse
        // only its transport, never its server-side conversation context.
        let Some(replay) = persistent_ws_full_replay_request(request, input) else {
            return PersistentWsResult::Failed("invalid full replay request".into());
        };
        replay
    } else {
        let mut continuation_request =
            persistent_ws_delta_request(request, &incremental_items, &previous_response_id);
        if !full_replay && state.message_count > 0 {
            add_cache_comparison(
                &mut continuation_request,
                OpenAIProvider::is_chatgpt_mode(&*credentials.read().await),
                &previous_response_id,
            );
        }
        continuation_request["store"] = serde_json::json!(false);
        continuation_request["parallel_tool_calls"] = serde_json::json!(false);

        continuation_request
    };

    replay::log_continuation_input(
        &continuation_request,
        &incremental_items,
        &previous_response_id,
        input_item_count,
        state,
        full_replay,
    );
    drop(incremental_items);

    let request_text = match serde_json::to_string(&continuation_request) {
        Ok(t) => t,
        Err(e) => return PersistentWsResult::Failed(format!("serialize error: {}", e)),
    };

    send_best_effort(
        tx,
        Ok(StreamEvent::ConnectionType {
            connection: "websocket/persistent-reuse".to_string(),
        }),
    )
    .await;

    // Send the continuation request on the existing WebSocket
    let send_started_at = Instant::now();
    emit_connection_phase(tx, jcode_message_types::ConnectionPhase::SendingRequest).await;
    // Health checks and event backpressure above can yield to a credential
    // change in another fork. Revalidate at the send boundary and keep the
    // read guard until the frame is flushed, not throughout generation.
    let send_credentials = credentials.read().await;
    if state.identity
        != openai_websocket_prewarm::prewarm_identity(
            &send_credentials,
            request.get("model").and_then(Value::as_str),
            request.get("service_tier").and_then(Value::as_str),
        )
    {
        *guard = None;
        return reset_socket(tx, WebSocketReset::IdentityChanged).await;
    }
    let usage_recorder = UsageRecorder::capture(&send_credentials, request);
    let ws_send_timeout = effective_https_idle_timeout(&continuation_request);
    if let Err(e) = send_websocket_frame(
        &mut state.ws_stream,
        WsMessage::Text(request_text),
        ws_send_timeout,
    )
    .await
    {
        return PersistentWsResult::Failed(format!("send error: {}", e));
    }
    drop(send_credentials);
    *recovery_phase = RecoveryPhase::InFlight;
    emit_connection_phase(tx, jcode_message_types::ConnectionPhase::WaitingForResponse).await;
    state.last_activity_at = Instant::now();
    jcode_base::logging::info(&format!(
        "Persistent WS continuation request sent in {}ms ({})",
        send_started_at.elapsed().as_millis(),
        incremental_stats.log_fields(),
    ));

    PendingContinuation {
        request_model,
        requested_tier,
        input_item_count,
        input_item_hashes,
        incremental_stats,
        usage_diag,
        usage_exhausted,
        usage_recorder,
        continuation_request,
    }
    .receive(guard, tx, recovery_phase)
    .await
}
