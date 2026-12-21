// Purpose: Open the provider stream for a blocking turn and consume events with network interruption classification and bounded retries.
// Invariants: Network failures retry only through the recovery tracker, and unrecoverable errors return with the full error chain.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_loops/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-core/src/lib.rs
// └── external: anyhow [runtime]
use super::*;
use crate::terminal_eprintln as eprintln;

impl Agent {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn receive_blocking_stream(
        &mut self,
        stream: &mut crate::provider::EventStream,
        round: &mut StreamRound,
        usage: &mut AttemptUsage,
        receipts: &mut ToolReceipts,
        status: Option<&crate::server::CaptureStatus>,
        preview_shown: &mut bool,
        api_start: Instant,
        request_images: &[(usize, usize)],
        context_limit_retries: &mut u32,
        network_recovery: &mut crate::network_retry::NetworkRecoveryTracker,
        print_output: bool,
        trace: bool,
    ) -> Result<StreamOutcome> {
        let mut usage_recorder = StreamUsageRecorder::new(&self.session.id);
        let mut _thinking_start: Option<Instant> = None;
        let mut retry_after_compaction = false;
        let mut retry_after_network_recovery = false;
        loop {
            let Some(next) = wait_for_provider(&self.graceful_shutdown, stream.next()).await else {
                usage_recorder.finish();
                return Ok(StreamOutcome::Cancelled);
            };
            let Some(event) = next else { break };
            let event = match self.prepare_stream_item(
                event,
                round.executed_native_tool || round.saw_message_end,
                &mut round.text_content,
                &mut round.tool_calls,
                &mut round.sdk_tool_results,
                None,
            ) {
                Ok(event) => event,
                Err(e) if self.provider.owns_agent_loop() => {
                    self.checkpoint_relay_error(&crate::util::format_error_chain(&e));
                    return Err(e);
                }
                Err(e) => {
                    let err_str = crate::util::format_error_chain(&e);
                    usage_recorder.finish();
                    if self.try_auto_compact_after_context_limit(&err_str, request_images) {
                        self.record_failed_account_route(&err_str);
                        log_agent_provider_stream_lifecycle(
                            logging::LogLevel::Warn,
                            self,
                            "stream_error_retry_after_compaction",
                            api_start,
                            vec![
                                ("mode", "blocking".to_string()),
                                ("error", err_str.clone()),
                                (
                                    "context_limit_retries",
                                    (*context_limit_retries + 1).to_string(),
                                ),
                            ],
                        );
                        Self::count_compaction_retry(context_limit_retries)?;
                        retry_after_compaction = true;
                        break;
                    }
                    // Committed work carries INFERENCE_NO_REPLAY, which is never a network retry.
                    if let Some(reason) = super::super::streaming::stream_interruption(&e) {
                        match self
                            .wait_for_network_recovery_blocking(
                                network_recovery,
                                &reason,
                                &err_str,
                                false,
                                print_output,
                                !round.text_content.is_empty(),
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
                        vec![("mode", "blocking".to_string()), ("error", err_str)],
                    );
                    return Err(e);
                }
            };

            receipts.observe(&event, round.saw_message_end)?;
            if let Some(status) = status
                && !matches!(event, StreamEvent::TokenUsage { .. })
            {
                status.observe(&event);
            }
            round.executed_native_tool |= crate::network_retry::stream_event_commits_work(&event);
            match self
                .apply_blocking_event(
                    round,
                    &mut usage_recorder,
                    usage,
                    receipts,
                    status,
                    preview_shown,
                    &mut _thinking_start,
                    event,
                    print_output,
                    trace,
                )
                .await?
            {
                EventAction::End => break,
                EventAction::Next => continue,
                // prepare_stream_item turns Error events into the `Err` path
                // above, so compaction and network recovery are handled there.
                EventAction::Error(message, retry_after_secs) => {
                    if trace {
                        eprintln!("[trace] stream_error {}", message);
                    }
                    usage_recorder.finish();
                    return Err(StreamError::new(message, retry_after_secs)
                        .with_side_effects(round.executed_native_tool)
                        .into());
                }
            }
        }

        usage_recorder.finish();
        if retry_after_compaction {
            log_agent_provider_stream_lifecycle(
                logging::LogLevel::Info,
                self,
                "retry_after_compaction",
                api_start,
                vec![("mode", "blocking".to_string())],
            );
            return Ok(StreamOutcome::Retry);
        }
        if !retry_after_network_recovery
            && !self.provider.owns_agent_loop()
            && !round.saw_message_end
            && !round.executed_native_tool
            && !self.is_graceful_shutdown()
            && !self.provider.handles_tools_internally()
        {
            match self
                .wait_for_network_recovery_blocking(
                    network_recovery,
                    "stream ended unexpectedly without message completion",
                    "stream EOF before message_end",
                    true,
                    print_output,
                    !round.text_content.is_empty(),
                )
                .await
            {
                NetworkRecoveryAction::Retry => {
                    retry_after_network_recovery = true;
                }
                NetworkRecoveryAction::Cancelled => return Ok(StreamOutcome::Cancelled),
                NetworkRecoveryAction::GiveUp => {}
            }
        }
        if retry_after_network_recovery {
            log_agent_provider_stream_lifecycle(
                logging::LogLevel::Info,
                self,
                "retry_after_network_recovery",
                api_start,
                vec![("mode", "blocking".to_string())],
            );
            return Ok(StreamOutcome::Retry);
        }
        self.checkpoint_receipts(
            &mut round.text_content,
            &mut round.tool_calls,
            &mut round.sdk_tool_results,
            None,
        )?;
        if self.is_graceful_shutdown() {
            return Ok(StreamOutcome::Cancelled);
        }
        receipts.finish_attempt(
            self.provider.as_ref(),
            &mut round.tool_calls,
            round.saw_message_end,
            !round.streaming_tools.is_empty() || !round.sdk_tool_results.is_empty(),
            round.stop_reason.as_deref(),
        )?;
        // Opening a stream is not success: the provider can reject the
        // context in a later SSE error or terminate the body early.
        *context_limit_retries = 0;
        network_recovery.record_success();

        Ok(StreamOutcome::Complete)
    }
}
