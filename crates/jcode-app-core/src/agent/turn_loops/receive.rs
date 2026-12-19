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
            let event = match event {
                Ok(event) => event,
                Err(e) if self.provider.owns_agent_loop() => return Err(e),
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
                        *context_limit_retries += 1;
                        if *context_limit_retries > Self::MAX_CONTEXT_LIMIT_RETRIES {
                            logging::warn(
                                "Context-limit compaction retry limit reached; giving up",
                            );
                            return Err(anyhow::anyhow!(
                                "Context limit exceeded after {} compaction retries",
                                Self::MAX_CONTEXT_LIMIT_RETRIES
                            ));
                        }
                        retry_after_compaction = true;
                        break;
                    }
                    if !round.executed_native_tool
                        && !round.saw_message_end
                        && let Some(reason) =
                            crate::network_retry::classify_network_interruption(e.as_ref())
                    {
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

            match self
                .apply_blocking_event(
                    round,
                    &mut usage_recorder,
                    &mut _thinking_start,
                    event,
                    print_output,
                    trace,
                )
                .await?
            {
                EventAction::End => break,
                EventAction::Next => continue,
                EventAction::Error(message, retry_after_secs) => {
                    if trace {
                        eprintln!("[trace] stream_error {}", message);
                    }
                    usage_recorder.finish();
                    if self.try_auto_compact_after_context_limit(&message, request_images) {
                        log_agent_provider_stream_lifecycle(
                            logging::LogLevel::Warn,
                            self,
                            "stream_event_retry_after_compaction",
                            api_start,
                            vec![
                                ("mode", "blocking".to_string()),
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
                            return Err(anyhow::anyhow!(
                                "Context limit exceeded after {} compaction retries",
                                Self::MAX_CONTEXT_LIMIT_RETRIES
                            ));
                        }
                        retry_after_compaction = true;
                        break;
                    }
                    if retry_after_secs.is_none()
                        && !round.executed_native_tool
                        && !round.saw_message_end
                        && let Some(reason) = crate::network_retry::classify_message(&message)
                    {
                        match self
                            .wait_for_network_recovery_blocking(
                                network_recovery,
                                &reason,
                                &message,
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
                    log_agent_provider_stream_lifecycle(
                        logging::LogLevel::Error,
                        self,
                        "stream_event_error",
                        api_start,
                        vec![
                            ("mode", "blocking".to_string()),
                            ("error", message.clone()),
                            (
                                "retry_after_secs",
                                retry_after_secs
                                    .map(|seconds| seconds.to_string())
                                    .unwrap_or_else(|| "none".to_string()),
                            ),
                        ],
                    );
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
            && !round.saw_message_end
            && !round.executed_native_tool
            && !self.is_graceful_shutdown()
            && round.text_content.is_empty()
            && round.tool_calls.is_empty()
            && round.streaming_tools.is_empty()
            && round.reasoning_content.is_empty()
            && round.provider_native_items.is_empty()
        {
            match self
                .wait_for_network_recovery_blocking(
                    network_recovery,
                    "stream ended unexpectedly without message completion",
                    "stream EOF before message_end",
                    true,
                    print_output,
                    false,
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
        network_recovery.record_success();

        Ok(StreamOutcome::Complete)
    }
}
