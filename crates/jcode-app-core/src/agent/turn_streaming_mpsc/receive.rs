// Purpose: Consume the provider stream for a client turn with cancellation, throttled activity marks, network recovery and limit-reached stops.
// Invariants: Held batched output is flushed when the stream ends, and failover route changes are announced and persisted before returning.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

impl Agent {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn receive_client_stream(
        &mut self,
        stream: &mut crate::provider::EventStream,
        round: &mut StreamRound,
        live: &mut LiveStream,
        event_tx: &BatchingSender,
        api_start: Instant,
        route: &RequestRoute,
        request_images: &[(usize, usize)],
        context_limit_retries: &mut u32,
        network_recovery: &mut crate::network_retry::NetworkRecoveryTracker,
        message_ended: &mut bool,
    ) -> Result<StreamOutcome> {
        // Throttled "this session is alive" marks while tokens stream, so
        // swarm status can distinguish a busy worker from a dead one
        // without paying a registry lock per token.
        let mut activity_mark_last = Instant::now()
            .checked_sub(std::time::Duration::from_secs(10))
            .unwrap_or_else(Instant::now);
        let mut usage_recorder = StreamUsageRecorder::new(&self.session.id);
        let mut retry_after_network_recovery = false;
        let mut retry_after_compaction = false;
        let mut keepalive = stream_keepalive_ticker();
        loop {
            let Some(event) = (tokio::select! {
                _ = keepalive.tick() => {
                    send_stream_keepalive_mpsc(event_tx.raw());
                    continue;
                }
                _ = async {
                    match event_tx.deadline() {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    event_tx.flush();
                    continue;
                }
                event = wait_for_provider(&self.graceful_shutdown, stream.next()) => event,
            }) else {
                log_agent_provider_stream_lifecycle(
                    logging::LogLevel::Warn,
                    self,
                    "stream_cancelled",
                    api_start,
                    vec![
                        ("mode", "mpsc".to_string()),
                        ("reason", "graceful_shutdown".to_string()),
                    ],
                );
                logging::info(
                    "Graceful shutdown/cancel while waiting for API stream event - stopping stream",
                );
                break;
            };

            if activity_mark_last.elapsed() >= std::time::Duration::from_secs(2) {
                activity_mark_last = Instant::now();
                crate::session_metrics::record_activity(&self.session.id);
            }
            let Some(event) = event else {
                log_agent_provider_stream_lifecycle(
                    if round.saw_message_end {
                        logging::LogLevel::Info
                    } else {
                        logging::LogLevel::Warn
                    },
                    self,
                    "stream_eof",
                    api_start,
                    vec![
                        ("mode", "mpsc".to_string()),
                        ("saw_message_end", round.saw_message_end.to_string()),
                    ],
                );
                let has_partial_output = !round.text_content.is_empty()
                    || !round.tool_calls.is_empty()
                    || !round.streaming_tools.is_empty()
                    || live.reasoning_open
                    || !round.reasoning_content.is_empty()
                    || !round.provider_native_items.is_empty();
                if !round.saw_message_end
                    && !round.executed_native_tool
                    && !has_partial_output
                    && !self.is_graceful_shutdown()
                {
                    match self
                        .wait_for_network_recovery_mpsc(
                            network_recovery,
                            "stream ended unexpectedly without message completion",
                            "stream EOF before message_end",
                            true,
                            false,
                            event_tx,
                        )
                        .await
                    {
                        NetworkRecoveryAction::Retry => {
                            retry_after_network_recovery = true;
                            break;
                        }
                        NetworkRecoveryAction::Cancelled => return Ok(StreamOutcome::Cancelled),
                        NetworkRecoveryAction::GiveUp => {}
                    }
                }
                break;
            };
            let event = match event {
                Ok(event) => event,
                Err(e) if self.provider.owns_agent_loop() => {
                    usage_recorder.finish();
                    return Err(e);
                }
                Err(e) => {
                    usage_recorder.finish();
                    let err_str = crate::util::format_error_chain(&e);
                    if self.try_auto_compact_after_context_limit(&err_str, request_images) {
                        self.record_failed_account_route(&err_str);
                        log_agent_provider_stream_lifecycle(
                            logging::LogLevel::Warn,
                            self,
                            "stream_error_retry_after_compaction",
                            api_start,
                            vec![
                                ("mode", "mpsc".to_string()),
                                ("error", err_str.clone()),
                                (
                                    "context_limit_retries",
                                    (*context_limit_retries + 1).to_string(),
                                ),
                            ],
                        );
                        *context_limit_retries += 1;
                        if *context_limit_retries > Self::MAX_CONTEXT_LIMIT_RETRIES {
                            logging::warn(
                                "Context-limit compaction retry limit reached; giving up",
                            );
                            send_turn_event(
                                event_tx,
                                ServerEvent::TurnStopped {
                                    reason: crate::protocol::TurnStopReason::LimitReached,
                                    message: format!(
                                        "Context limit exceeded after {} compaction retries",
                                        Self::MAX_CONTEXT_LIMIT_RETRIES
                                    ),
                                    provider_stop_reason: None,
                                },
                            );
                            return Err(anyhow::anyhow!(
                                "Context limit exceeded after {} compaction retries",
                                Self::MAX_CONTEXT_LIMIT_RETRIES
                            ));
                        }
                        retry_after_compaction = true;
                        send_turn_event(event_tx, self.take_recovery_compaction_event());
                        break;
                    }
                    if !round.executed_native_tool
                        && !round.saw_message_end
                        && let Some(reason) =
                            crate::network_retry::classify_network_interruption(e.as_ref())
                    {
                        let has_partial_output = !round.text_content.is_empty()
                            || !round.tool_calls.is_empty()
                            || !round.streaming_tools.is_empty()
                            || live.reasoning_open
                            || !round.reasoning_content.is_empty()
                            || !round.provider_native_items.is_empty();
                        match self
                            .wait_for_network_recovery_mpsc(
                                network_recovery,
                                &reason,
                                &err_str,
                                false,
                                has_partial_output,
                                event_tx,
                            )
                            .await
                        {
                            NetworkRecoveryAction::Retry => {
                                retry_after_network_recovery = true;
                                break;
                            }
                            NetworkRecoveryAction::Cancelled => {
                                return Ok(StreamOutcome::Cancelled);
                            }
                            NetworkRecoveryAction::GiveUp => {}
                        }
                    }
                    self.record_failed_account_route(&err_str);
                    log_agent_provider_stream_lifecycle(
                        logging::LogLevel::Error,
                        self,
                        "stream_error",
                        api_start,
                        vec![("mode", "mpsc".to_string()), ("error", err_str)],
                    );
                    // Out-of-credit failover may have moved the provider to
                    // another profile before this stream failed. Tell
                    // clients and persist it, or they keep showing the old
                    // route while the next turn goes to the new one.
                    event_tx.flush();
                    self.sync_request_route(event_tx, route);
                    return Err(e);
                }
            };

            match self
                .apply_client_event(
                    round,
                    live,
                    &mut usage_recorder,
                    event_tx,
                    api_start,
                    message_ended,
                    event,
                )
                .await
            {
                EventAction::End => break,
                EventAction::Next => continue,
                EventAction::Error(message, retry_after_secs) => {
                    usage_recorder.finish();
                    if self.try_auto_compact_after_context_limit(&message, request_images) {
                        log_agent_provider_stream_lifecycle(
                            logging::LogLevel::Warn,
                            self,
                            "stream_event_retry_after_compaction",
                            api_start,
                            vec![
                                ("mode", "mpsc".to_string()),
                                ("error", message.clone()),
                                (
                                    "context_limit_retries",
                                    (*context_limit_retries + 1).to_string(),
                                ),
                            ],
                        );
                        *context_limit_retries += 1;
                        if *context_limit_retries > Self::MAX_CONTEXT_LIMIT_RETRIES {
                            logging::warn(
                                "Context-limit compaction retry limit reached; giving up",
                            );
                            send_turn_event(
                                event_tx,
                                ServerEvent::TurnStopped {
                                    reason: crate::protocol::TurnStopReason::LimitReached,
                                    message: format!(
                                        "Context limit exceeded after {} compaction retries",
                                        Self::MAX_CONTEXT_LIMIT_RETRIES
                                    ),
                                    provider_stop_reason: None,
                                },
                            );
                            return Err(anyhow::anyhow!(
                                "Context limit exceeded after {} compaction retries",
                                Self::MAX_CONTEXT_LIMIT_RETRIES
                            ));
                        }
                        retry_after_compaction = true;
                        send_turn_event(event_tx, self.take_recovery_compaction_event());
                        break;
                    }
                    if retry_after_secs.is_none()
                        && !round.executed_native_tool
                        && !round.saw_message_end
                        && let Some(reason) = crate::network_retry::classify_message(&message)
                    {
                        let has_partial_output = !round.text_content.is_empty()
                            || !round.tool_calls.is_empty()
                            || !round.streaming_tools.is_empty()
                            || live.reasoning_open
                            || !round.reasoning_content.is_empty()
                            || !round.provider_native_items.is_empty();
                        match self
                            .wait_for_network_recovery_mpsc(
                                network_recovery,
                                &reason,
                                &message,
                                false,
                                has_partial_output,
                                event_tx,
                            )
                            .await
                        {
                            NetworkRecoveryAction::Retry => {
                                retry_after_network_recovery = true;
                                break;
                            }
                            NetworkRecoveryAction::Cancelled => {
                                return Ok(StreamOutcome::Cancelled);
                            }
                            NetworkRecoveryAction::GiveUp => {}
                        }
                    }
                    log_agent_provider_stream_lifecycle(
                        logging::LogLevel::Error,
                        self,
                        "stream_event_error",
                        api_start,
                        vec![
                            ("mode", "mpsc".to_string()),
                            ("error", message.clone()),
                            (
                                "retry_after_secs",
                                retry_after_secs
                                    .map(|seconds| seconds.to_string())
                                    .unwrap_or_else(|| "none".to_string()),
                            ),
                        ],
                    );
                    event_tx.flush();
                    self.sync_request_route(event_tx, route);
                    return Err(StreamError::new(message, retry_after_secs)
                        .with_side_effects(round.executed_native_tool)
                        .into());
                }
            }
        }

        if round.saw_message_end {
            send_turn_event(
                event_tx,
                ServerEvent::StatusDetail {
                    detail: crate::protocol::turn_step_detail(if round.tool_calls.is_empty() {
                        "saving response"
                    } else {
                        "saving response, preparing tools"
                    }),
                },
            );
        }
        // The stream is over, so no timer will flush what is still held.
        event_tx.flush();
        usage_recorder.finish();
        self.sync_request_route(event_tx, route);
        if retry_after_compaction {
            log_agent_provider_stream_lifecycle(
                logging::LogLevel::Info,
                self,
                "retry_after_compaction",
                api_start,
                vec![("mode", "mpsc".to_string())],
            );
            return Ok(StreamOutcome::Retry);
        }
        if retry_after_network_recovery {
            log_agent_provider_stream_lifecycle(
                logging::LogLevel::Info,
                self,
                "retry_after_network_recovery",
                api_start,
                vec![("mode", "mpsc".to_string())],
            );
            return Ok(StreamOutcome::Retry);
        }
        network_recovery.record_success();

        Ok(StreamOutcome::Complete)
    }
}
