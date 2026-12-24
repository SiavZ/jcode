// Purpose: Drive the reserved provider loop and batch output for connected session clients.
// Invariants: Check persistence ownership and session leases before streaming and release guards on every exit.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/cache_monitor.rs
// ├── crates/jcode-app-core/src/agent/cache_request.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/compaction/image_recovery.rs
// ├── crates/jcode-app-core/src/agent/compaction/recovery.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/environment.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent/interrupts/delivery.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/session_lease_check.rs
// ├── crates/jcode-app-core/src/agent/stream_lifecycle.rs
// ├── crates/jcode-app-core/src/agent/stream_request_preparation.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/tool_history.rs
// ├── crates/jcode-app-core/src/agent/turn_loop_policy.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership/swarm_nudge.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/display.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/response.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_helpers.rs
// ├── crates/jcode-app-core/src/agent/utils.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/video.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/subscription_notice.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent/cache_monitor_tests.rs
// ├── crates/jcode-app-core/src/agent/model_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/retry_rollback_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/serverless_route_safety_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route/serverless_relay.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/usage_history.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming/interleave.rs
// └── crates/jcode-app-core/src/agent_tests/tool_streaming/usage.rs
use super::response::ResponseAction;
use super::*;
use std::sync::atomic::Ordering;

impl Agent {
    #[cfg(test)]
    pub(in crate::agent) async fn run_turn_streaming_mpsc(
        &mut self,
        raw_event_tx: mpsc::UnboundedSender<ServerEvent>,
    ) -> Result<()> {
        self.run_reserved_turn_streaming_mpsc(&self.claim_server_turn()?, raw_event_tx)
            .await
    }

    pub(in crate::agent) async fn run_reserved_turn_streaming_mpsc(
        &mut self,
        lease: &TurnLease,
        raw_event_tx: mpsc::UnboundedSender<ServerEvent>,
    ) -> Result<()> {
        self.ensure_provider_conversation_reset().await?;
        // Holds streamed text back while no attached client is focused. Every
        // other event flushes it first, and so does dropping this on return.
        let event_tx =
            crate::stream_batching::BatchingSender::new(raw_event_tx, self.session.id.clone());
        let _runtime_activity =
            crate::runtime_activity::global().try_enter_session(&self.session.id)?;
        let ownership = crate::util::run_blocking_io(|| {
            crate::session::Session::lock_persistence(&self.session.id)
        })?;
        self.ensure_session_lease()?;
        self.set_log_context();
        let usage_turn_id = self.model_usage_turn_id();
        // Mark this session as actively streaming for presence UIs (e.g. the
        // macOS menu bar indicator). Cleared automatically on every exit path.
        let _streaming_guard = crate::session::StreamingGuard::new(self.session.id.clone());
        drop(ownership);
        // Register this turn's cancel signal in the process-global registry so
        // a cancel routed through *any* control handle for this session (even a
        // stale one built for a different agent object, e.g. after a
        // reattach/reload) aborts this in-flight stream immediately (issue #428).
        let _turn_cancel_guard = crate::turn_cancel_registry::register_active_turn(
            &self.session.id,
            self.graceful_shutdown.clone(),
        );
        // The turn's input is saved, and a daemon exit from here on records the
        // turn as cut. Only now may it settle the intent it was accepted for.
        crate::server::recovery_input_saved(&self.session.id, lease.identity());
        self.settle_soft_interrupts();
        self.last_turn_no_reply = false;
        let mut message_ended = false;
        let trace = trace_enabled();
        let mut context_limit_retries = 0u32;

        let mut retries = ContinuationCounts::default();
        let mut receipts = ToolReceipts::default();
        self.publish_starting_account_notices(event_tx.raw()).await;

        let mut network_recovery = crate::network_retry::NetworkRecoveryTracker::new();

        'turn_loop: loop {
            self.ensure_turn_policy_supported()?;
            // Never open a new provider request after a cancel. Several paths
            // `continue` this loop (compaction retry, incomplete/stranded
            // continuation, empty-response recovery, soft-interrupt injection),
            // and without this check an Esc that landed during a stream could
            // be followed by another full request, which looks to the user like
            // the interrupt was ignored (issue #732, regression of #428).
            if lease.was_interrupted(&self.graceful_shutdown) {
                logging::info("Cancel observed at turn-loop head - not starting another request");
                break;
            }
            if let Some(block) = self.session.migration_lease_block() {
                logging::info(&format!(
                    "Session migrated mid-turn - stopping local turn loop: {block}"
                ));
                break;
            }
            let repaired = self.repair_missing_tool_outputs();
            if repaired > 0 {
                logging::warn(&format!(
                    "Recovered {} missing tool output(s) before API call",
                    repaired
                ));
            }
            let (tools, split_prompt, messages) = self.prepare_stream_request(&event_tx).await;
            if self.provider.owns_agent_loop() && messages.is_empty() {
                break;
            }

            let messages =
                crate::message::video::request_snapshot(messages, self.provider.as_ref())?;
            let messages: std::sync::Arc<[Message]> = messages.into();
            // Non-blocking memory: uses pending result from last turn, spawns check for next turn
            let memory_pending = if self.provider.owns_agent_loop() {
                None
            } else {
                self.build_memory_prompt_nonblocking_shared(
                    std::sync::Arc::clone(&messages),
                    Some(std::sync::Arc::new({
                        let event_tx = event_tx.raw().clone();
                        move |event| {
                            if event_tx.send(event).is_err() {
                                logging::debug("Memory event receiver disconnected");
                            }
                        }
                    })),
                )
            };
            // Use split prompt for better caching - static content cached, dynamic not
            self.log_prompt_prefix_accounting(&split_prompt, &tools);

            // Check for client-side cache violations before memory injection.
            // Memory is an ephemeral suffix that changes each turn; tracking it would cause
            // false-positive violations every turn (prior turn's memory ≠ current history prefix).
            self.record_client_cache_request(&messages);

            // `messages` now owns the provider-facing request snapshot. Do not
            // retain the session's second, derived copy for the entire network
            // wait and response stream.
            self.session.release_provider_messages_cache();

            let mut cache_signature_messages =
                if crate::config::config().features.message_timestamps {
                    Message::with_timestamps(&messages)
                } else {
                    messages.iter().cloned().collect()
                };
            let mut ephemeral_signature_messages = Vec::new();

            // Inject memory as a user message at the end (preserves cache prefix)
            let mut messages_with_memory: Vec<Message> = messages.iter().cloned().collect();
            if let Some(memory) = memory_pending.as_ref() {
                let memory_count = memory.count.max(1);
                let computed_age_ms = memory.computed_at.elapsed().as_millis() as u64;
                crate::memory::record_injected_prompt(
                    &memory.prompt,
                    memory_count,
                    computed_age_ms,
                );
                self.record_memory_injection_in_session(memory);
                send_turn_event(
                    &event_tx,
                    ServerEvent::MemoryInjected {
                        count: memory_count,
                        prompt: memory.prompt.clone(),
                        display_prompt: memory.display_prompt.clone(),
                        prompt_chars: memory.prompt.chars().count(),
                        computed_age_ms,
                    },
                );
                let (memory_msg, persisted) = self.prepare_memory_injection_message(memory);
                if !persisted {
                    ephemeral_signature_messages.push(memory_msg.clone());
                } else {
                    cache_signature_messages.push(memory_msg.clone());
                }
                messages_with_memory.push(memory_msg);
            }
            // Surface background plan-limit hits once so the user sees the
            // upgrade prompt in the reply (see turn_loops for rationale).
            if let Some(notice) = (self.memory_enabled && !self.provider.owns_agent_loop())
                .then(crate::subscription_notice::take)
                .flatten()
            {
                crate::subscription_notice::show_upgrade_card(&notice, &self.session.id);
                let reminder = Message::user(&Self::plan_limit_reminder(&notice));
                ephemeral_signature_messages.push(reminder.clone());
                messages_with_memory.push(reminder);
            }

            logging::info(&format!(
                "API call starting: {} messages, {} tools",
                messages_with_memory.len(),
                tools.len()
            ));
            let api_start = Instant::now();

            let stamped = (crate::config::config().features.message_timestamps
                && !self.provider.owns_agent_loop())
            .then(|| Message::with_timestamps(&messages_with_memory));
            let send_messages = stamped.as_deref().unwrap_or(&messages_with_memory);
            let request_images = self.image_positions_for_request(send_messages);
            let prompt_has_recent_tool_result = Self::messages_end_with_tool_result(send_messages);
            let provider = Arc::clone(&self.provider);
            // A provider can fall back to another model during the stream.
            // Capture its identity so completion syncs the session and clients.
            let model_at_request_start = provider.model().to_string();
            // Out-of-credit failover can move the turn to another
            // OpenAI-compatible profile serving the same model id, so the
            // model alone does not reveal the switch.
            let provider_at_request_start = provider.display_name();
            let credential_at_request_start = provider.active_resolved_credential();
            let oauth_account_label_at_request_start = provider.serving_oauth_account_label();
            let oauth_email_at_request_start =
                crate::server::provider_oauth_email(provider.as_ref());

            // Mid-stream serving-identity updates advance these fields, so the
            // end-of-stream route sync compares against what clients last saw.
            // See `publish_serving_identity`.
            let mut route = RequestRoute {
                model_at_request_start,
                provider_at_request_start,
                credential_at_request_start,
                oauth_email_at_request_start,
                oauth_account_label_at_request_start,
            };
            let resume_session_id = self.provider_session_id.clone();
            self.last_status_detail = None;
            let system_signature_text =
                cache_system_signature(&split_prompt.static_part, &split_prompt.dynamic_part);
            let kv_request = kv_cache_request_event(
                &cache_signature_messages,
                &tools,
                &system_signature_text,
                &ephemeral_signature_messages,
            );
            drop(system_signature_text);
            self.begin_kv_cache_monitor_request(&kv_request, &route.model_at_request_start);
            if let Err(error) = event_tx.send(kv_request) {
                logging::debug(&format!("KV request event receiver disconnected: {error}"));
            }
            drop(cache_signature_messages);
            drop(ephemeral_signature_messages);
            let mut usage = AttemptUsage::for_provider(self.provider.as_ref());
            let mut keepalive = stream_keepalive_ticker();
            provider.set_host_tool_executor_available(true);
            let Some(binding) =
                wait_for_provider(&self.graceful_shutdown, self.tool_approval_binding()).await
            else {
                logging::info("Turn cancelled while checking the host's access mode");
                return Ok(());
            };
            provider.bind_tool_approval(binding);
            provider.bind_session(&self.session.id);
            provider.bind_session_context(&crate::session_env::session_launch_context(
                &self.session.id,
            ));
            let mut stream = {
                provider.set_session_id(&self.session.id);
                provider.set_soft_interrupt_queue(self.soft_interrupt_queue());
                let mut request = std::pin::pin!(provider.complete_split(
                    send_messages,
                    &tools,
                    &split_prompt.static_part,
                    &split_prompt.dynamic_part,
                    resume_session_id.as_deref(),
                ));
                loop {
                    tokio::select! {
                        _ = keepalive.tick() => {
                            send_stream_keepalive_mpsc(event_tx.raw());
                        }
                        result = wait_for_provider(&self.graceful_shutdown, &mut request) => {
                            let Some(result) = result else {
                                logging::info(
                                    "Graceful shutdown/cancel before API stream opened - stopping turn",
                                );
                                return Ok(());
                            };
                            self.sync_bound_account_route();
                            match result {
                                Ok(stream) => break stream,
                                Err(e) if self.provider.owns_agent_loop() => {
                                    self.checkpoint_relay_error(&crate::util::format_error_chain(&e));
                                    return Err(e);
                                }
                                Err(e) if self.provider.handles_tools_internally() => {
                                    return Err(Self::fence_internal_tool_error(e, false));
                                }
                                Err(e) => {
                                    let err_chain = crate::util::format_error_chain(&e);
                                    if self.try_auto_compact_after_context_limit(&err_chain, &request_images) {
                                        self.record_failed_account_route(&err_chain);
                                        context_limit_retries += 1;
                                        if context_limit_retries > Self::MAX_CONTEXT_LIMIT_RETRIES {
                                            logging::warn(
                                                "Context-limit compaction retry limit reached; giving up",
                                            );
                                            send_turn_event(&event_tx, ServerEvent::TurnStopped {
                                                reason: crate::protocol::TurnStopReason::LimitReached,
                                                message: format!("Context limit exceeded after {} compaction retries", Self::MAX_CONTEXT_LIMIT_RETRIES),
                                                provider_stop_reason: None,
                                            });
                                            return Err(anyhow::anyhow!(
                                                "Context limit exceeded after {} compaction retries",
                                                Self::MAX_CONTEXT_LIMIT_RETRIES
                                            ));
                                        }
                                        send_turn_event(&event_tx, self.take_recovery_compaction_event());
                                        continue 'turn_loop;
                                    }
                                    event_tx.flush();
                                    self.sync_request_route(&event_tx, &route);
                                    if let Some(reason) =
                                        crate::network_retry::classify_network_interruption(
                                            e.as_ref(),
                                        )
                                    {
                                        match self
                                            .wait_for_network_recovery_mpsc(
                                                &mut network_recovery,
                                                &reason,
                                                &err_chain,
                                                false,
                                                false,
                                                &event_tx,
                                            )
                                            .await
                                        {
                                            NetworkRecoveryAction::Retry => continue 'turn_loop,
                                            NetworkRecoveryAction::Cancelled => return Ok(()),
                                            NetworkRecoveryAction::GiveUp => {}
                                        }
                                    }
                                    self.record_failed_account_route(&err_chain);
                                    return Err(e);
                                }
                            }
                        }
                    }
                }
            };

            // `complete_split` has consumed the request and returned an owned
            // response stream. Keeping these full transcript snapshots alive
            // while tokens arrive needlessly multiplies active-session memory.
            drop(stamped);
            drop(messages_with_memory);
            drop(memory_pending);
            drop(messages);
            drop(split_prompt);

            logging::info(&format!(
                "API stream opened in {:.2}s",
                api_start.elapsed().as_secs_f64()
            ));
            log_agent_provider_stream_lifecycle(
                logging::LogLevel::Info,
                self,
                "stream_opened",
                api_start,
                vec![("mode", "mpsc".to_string())],
            );

            let mut live = LiveStream::new(self);
            let mut round = StreamRound::new(self.provider.name().to_string());
            round.ran_tools = Arc::clone(&lease.ran_tools);
            if self.provider.owns_agent_loop() && !self.provider.relays_remote_agent_activity() {
                round.ran_tools.store(true, Ordering::Relaxed); // It may not report its own tools.
            }
            match self
                .receive_client_stream(
                    &mut stream,
                    &mut round,
                    &mut live,
                    &mut usage,
                    &mut receipts,
                    &event_tx,
                    api_start,
                    &mut route,
                    &request_images,
                    &mut context_limit_retries,
                    &mut network_recovery,
                    &mut message_ended,
                )
                .await?
            {
                StreamOutcome::Cancelled => return Ok(()),
                StreamOutcome::Retry => continue,
                StreamOutcome::Complete => {}
            }
            let assistant_message_id = match self
                .finish_client_response(
                    &mut round,
                    &mut live,
                    &usage,
                    &event_tx,
                    api_start,
                    &usage_turn_id,
                    prompt_has_recent_tool_result,
                    &mut retries,
                )
                .await?
            {
                ResponseAction::Complete => break,
                ResponseAction::Continue => continue,
                ResponseAction::Tools(id) => id,
            };
            if self
                .execute_client_tools(
                    round,
                    assistant_message_id,
                    &tools,
                    &mut retries.consecutive_malformed_tool_rounds,
                    &event_tx,
                    live.inline_output_tap,
                    trace,
                )
                .await?
                .is_break()
            {
                break;
            }
            // === INJECTION POINT D: All tools done, before next API call ===
            // This is the safest point for non-urgent injection since all tool_results
            // have been added and the conversation is in a valid state.
            if let PostToolInterruptOutcome::SoftInterrupt { injected, point } =
                self.take_post_tool_soft_interrupt(&lease.swarm_nudge, &tools)
            {
                for event in Self::build_soft_interrupt_events(injected, point, None) {
                    send_turn_event(&event_tx, event);
                }
            }
            // No provider stream or foreground tool is live at point D. The
            // gateway will send a receipt instead of committing a partial answer.
            if !self.is_graceful_shutdown()
                && crate::serverless_runtime::yield_after_tools(self).await
            {
                break;
            }
        }

        Ok(())
    }
}
