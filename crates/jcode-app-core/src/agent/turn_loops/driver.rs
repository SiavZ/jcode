// Purpose: Drive provider requests, tool rounds and recovery for terminal and captured output.
// Invariants: Preserve turn ownership and reconcile account changes even when a request fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/compaction/image_recovery.rs
// ├── crates/jcode-app-core/src/agent/compaction/recovery.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/environment.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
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
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent/turn_loop_policy.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/response.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_blocking.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-app-core/src/agent/utils.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/cache_tracker.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/video.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-base/src/subscription_notice.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/model_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/prompting_profile_tests.rs
// ├── crates/jcode-app-core/src/agent/prompting_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/retry_rollback_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/serverless_route_safety_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent/turn_loops_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route/serverless_relay.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/usage_history.rs
// ├── crates/jcode-app-core/src/agent_tests/rewind.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming/interleave.rs
// └── crates/jcode-app-core/src/agent_tests/tool_streaming/usage.rs
use super::response::{BlockingOutcome, ToolNudges};
use super::*;

impl Agent {
    #[cfg(test)]
    pub(in crate::agent) async fn run_turn(&mut self, print_output: bool) -> Result<String> {
        self.run_turn_observed(&self.claim_server_turn()?, print_output, None)
            .await
    }

    /// Run turns until no more tool calls.
    pub(in crate::agent) async fn run_turn_observed(
        &mut self,
        lease: &TurnLease,
        print_output: bool,
        status: Option<&crate::server::CaptureStatus>,
    ) -> Result<String> {
        Ok(self
            .run_turn_with_outcome(lease, print_output, status)
            .await?
            .text)
    }

    pub(in crate::agent) async fn run_turn_with_outcome(
        &mut self,
        lease: &TurnLease,
        print_output: bool,
        status: Option<&crate::server::CaptureStatus>,
    ) -> Result<CapturedTurn> {
        let _runtime_activity =
            crate::runtime_activity::global().try_enter_session(&self.session.id)?;
        self.return_account_home_at_turn_start(None).await;
        let result = self.run_turn_inner(lease, print_output, status).await;
        // Persist an account move made by failover, on success and on error.
        self.sync_account_pins_after_stream(None);
        result
    }

    async fn run_turn_inner(
        &mut self,
        lease: &TurnLease,
        print_output: bool,
        status: Option<&crate::server::CaptureStatus>,
    ) -> Result<CapturedTurn> {
        self.ensure_execution_owner()?;
        self.ensure_provider_conversation_reset().await?;
        let ownership = crate::util::run_blocking_io(|| {
            crate::session::Session::lock_persistence(&self.session.id)
        })?;
        self.ensure_session_lease()?;
        self.set_log_context();
        let usage_turn_id = self.model_usage_turn_id();
        crate::session_metrics::record_turn(&self.session.id);
        // Mark this session as actively streaming for presence UIs (e.g. the
        // macOS menu bar indicator). Cleared automatically on every exit path.
        let _streaming_guard = crate::session::StreamingGuard::new(self.session.id.clone());
        drop(ownership);
        // Register this turn's cancel signal so session-level cancels reach
        // this in-flight turn even through stale control handles (issue #428).
        let _turn_cancel_guard = crate::turn_cancel_registry::register_active_turn(
            &self.session.id,
            self.graceful_shutdown.clone(),
        );
        let mut final_text = String::new();
        // Answers that were already final before a late soft interrupt continued
        // the turn; callers that capture the result must still get them.
        let mut answered_before_interrupt: Vec<String> = Vec::new();
        let mut preview_shown = false;
        let trace = trace_enabled();
        let mut context_limit_retries = 0u32;

        let mut retries = ContinuationCounts::default();
        let mut nudges = ToolNudges::default();
        let mut receipts = ToolReceipts::default();
        let mut network_recovery = crate::network_retry::NetworkRecoveryTracker::new();

        // The active-turn guard resets the signal on drop. Record the actual exit here.
        let interrupted = 'turn_loop: loop {
            self.ensure_turn_policy_supported()?;
            // Do not start another provider request once a cancel has been
            // observed; the loop is re-entered by several recovery paths
            // (issue #732, regression of #428).
            if self.is_graceful_shutdown() {
                logging::info("Cancel observed at turn-loop head - not starting another request");
                break true;
            }
            if let Some(block) = self.session.migration_lease_block() {
                logging::info(&format!(
                    "Session migrated mid-turn - stopping local turn loop: {block}"
                ));
                break true;
            }
            let repaired = self.repair_missing_tool_outputs();
            if repaired > 0 {
                logging::warn(&format!(
                    "Recovered {} missing tool output(s) before API call",
                    repaired
                ));
            }
            self.bind_provider_workspace();
            let (tools, split_prompt, messages) = if self.provider.owns_agent_loop() {
                self.native_agent_request()
            } else {
                // Start provider transport setup before deriving and potentially
                // compacting the request history. This is the first point where the
                // stable request settings are available.
                let mut tools = self.tool_definitions().await;
                let mut split_prompt = self.build_system_prompt_split(None);
                self.provider
                    .prewarm(&tools, &split_prompt.static_part)
                    .await;
                let (messages, compaction_event) = self.messages_for_provider();
                if let Some(event) = compaction_event {
                    // Reset cache tracker and tool lock on compaction since the message history changes
                    self.cache_tracker.reset();
                    self.kv_cache_monitor.reset();
                    self.locked_tools = None;
                    if print_output {
                        let tokens_str = event
                            .pre_tokens
                            .map_or_else(String::new, |t| format!(" ({t} tokens)"));
                        crate::terminal_println!(
                            "📦 Context compacted ({}){}",
                            event.trigger,
                            tokens_str
                        );
                    }
                    // Compaction clears the tool lock, so rebuild the foreground
                    // request metadata rather than relying on the pre-compaction snapshot.
                    tools = self.tool_definitions().await;
                    split_prompt = self.build_system_prompt_split(None);
                }

                (tools, split_prompt, messages)
            };

            if self.provider.owns_agent_loop() && messages.is_empty() {
                break false;
            }
            let messages =
                crate::message::video::request_snapshot(messages, self.provider.as_ref())?;
            let messages: std::sync::Arc<[Message]> = messages.into();
            // Non-blocking memory: uses pending result from last turn, spawns check for next turn
            let memory_pending = if self.provider.owns_agent_loop() {
                None
            } else {
                self.build_memory_prompt_nonblocking_shared(std::sync::Arc::clone(&messages), None)
            };
            // Use split prompt for better caching - static content cached, dynamic not
            self.log_prompt_prefix_accounting(&split_prompt, &tools);

            // Check for client-side cache violations before memory injection.
            // Memory is an ephemeral suffix that changes each turn; tracking it would cause
            // false-positive violations every turn (prior turn's memory ≠ current history prefix).
            self.record_client_cache_request(&messages);

            // The request snapshot now owns everything the provider needs. Drop
            // the session's derived transcript copy before the network wait.
            self.session.release_provider_messages_cache();

            // Inject memory as a user message at the end (preserves cache prefix)
            let mut messages_with_memory: Vec<Message> = messages.iter().cloned().collect();
            if let Some(memory) = memory_pending.as_ref() {
                let memory_count = memory.count.max(1);
                let age_ms = memory.computed_at.elapsed().as_millis() as u64;
                crate::memory::record_injected_prompt(&memory.prompt, memory_count, age_ms);
                self.record_memory_injection_in_session(memory);
                logging::info(&format!(
                    "Memory injected as message ({} chars)",
                    memory.prompt.len()
                ));
                let (memory_msg, _persisted) = self.prepare_memory_injection_message(memory);
                messages_with_memory.push(memory_msg);
            }
            if Self::should_inject_batch_nudge(
                nudges.batch_nudge_pending,
                tools.iter().any(|tool| tool.name == "batch"),
            ) {
                messages_with_memory.push(Message::user(Self::BATCH_NUDGE));
                nudges.batch_nudge_pending = false;
                nudges.sequential_single_tool_rounds = 0;
            }
            if !nudges.todo_nudge_sent
                && nudges.turn_tool_calls > Self::TOOL_CALLS_BEFORE_TODO_NUDGE
                && tools.iter().any(|tool| tool.name == "todo")
                && crate::todo::load_todos(&self.session.id)
                    .map(|t| t.is_empty())
                    .unwrap_or(false)
            {
                messages_with_memory.push(Message::user(Self::TODO_NUDGE));
                nudges.todo_nudge_sent = true;
            }
            // Background features (memory recall) can hit a plan limit with no
            // visible failure. Surface it once through the agent so every UI
            // shows the upgrade prompt instead of silently degrading.
            // Agents without memory (auth smoke tests, headless probes) leave
            // the notice for a user-facing session.
            if let Some(notice) = (self.memory_enabled && !self.provider.owns_agent_loop())
                .then(crate::subscription_notice::take)
                .flatten()
            {
                crate::subscription_notice::show_upgrade_card(&notice, &self.session.id);
                messages_with_memory.push(Message::user(&Self::plan_limit_reminder(&notice)));
            }

            logging::info(&format!(
                "API call starting: {} messages, {} tools",
                messages_with_memory.len(),
                tools.len()
            ));
            let api_start = Instant::now();
            if let Some(status) = status {
                status.request();
            }

            // Publish status for TUI to show during Task execution
            Bus::global().publish(BusEvent::SubagentStatus(SubagentStatus {
                session_id: self.session.id.clone(),
                status: "calling API".to_string(),
                model: Some(self.provider.model()),
            }));

            let stamped = (crate::config::config().features.message_timestamps
                && !self.provider.owns_agent_loop())
            .then(|| Message::with_timestamps(&messages_with_memory));
            let send_messages = stamped.as_deref().unwrap_or(&messages_with_memory);
            let request_images = self.image_positions_for_request(send_messages);
            let prompt_has_recent_tool_result = Self::messages_end_with_tool_result(send_messages);
            self.last_status_detail = None;
            self.provider.set_host_tool_executor_available(true);
            let Some(binding) =
                wait_for_provider(&self.graceful_shutdown, self.tool_approval_binding()).await
            else {
                break true;
            };
            self.provider.bind_tool_approval(binding);
            self.provider.bind_session(&self.session.id);
            self.provider
                .bind_session_context(&crate::session_env::turn_launch_context(
                    &self.session,
                    send_messages,
                ));
            self.provider.set_session_id(&self.session.id);
            self.provider
                .set_soft_interrupt_queue(self.soft_interrupt_queue());
            let mut usage = AttemptUsage::for_provider(self.provider.as_ref());
            let Some(completion) = wait_for_provider(
                &self.graceful_shutdown,
                self.provider.complete_split(
                    send_messages,
                    &tools,
                    &split_prompt.static_part,
                    &split_prompt.dynamic_part,
                    self.provider_session_id.as_deref(),
                ),
            )
            .await
            else {
                break true;
            };
            self.sync_bound_account_route();
            let mut stream = match completion {
                Ok(stream) => stream,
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
                        Self::count_compaction_retry(&mut context_limit_retries)?;
                        continue 'turn_loop;
                    }
                    if let Some(reason) =
                        crate::network_retry::classify_network_interruption(e.as_ref())
                    {
                        match self
                            .wait_for_network_recovery_blocking(
                                &mut network_recovery,
                                &reason,
                                &err_chain,
                                false,
                                print_output,
                                false,
                            )
                            .await
                        {
                            NetworkRecoveryAction::Retry => continue 'turn_loop,
                            NetworkRecoveryAction::Cancelled => break 'turn_loop true,
                            NetworkRecoveryAction::GiveUp => {}
                        }
                    }
                    self.record_failed_account_route(&err_chain);
                    return Err(e);
                }
            };

            // The provider returned an owned stream, so the request transcript
            // copies are no longer needed while the response is consumed.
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
                vec![("mode", "blocking".to_string())],
            );

            Bus::global().publish(BusEvent::SubagentStatus(SubagentStatus {
                session_id: self.session.id.clone(),
                status: "streaming".to_string(),
                model: Some(self.provider.model()),
            }));

            let mut round = StreamRound::new(self.provider.name().to_string());
            match self
                .receive_blocking_stream(
                    &mut stream,
                    &mut round,
                    &mut usage,
                    &mut receipts,
                    status,
                    &mut preview_shown,
                    api_start,
                    &request_images,
                    &mut context_limit_retries,
                    &mut network_recovery,
                    print_output,
                    trace,
                )
                .await?
            {
                StreamOutcome::Cancelled => break true,
                StreamOutcome::Retry => continue,
                StreamOutcome::Complete => {}
            }
            match self
                .finish_blocking_response(
                    &mut round,
                    &usage,
                    api_start,
                    &usage_turn_id,
                    prompt_has_recent_tool_result,
                    &mut retries,
                    &mut answered_before_interrupt,
                    print_output,
                )
                .await?
            {
                BlockingOutcome::Complete(text) => {
                    final_text = text;
                    break false;
                }
                BlockingOutcome::Continue => continue,
                BlockingOutcome::Tools(assistant_message_id) => {
                    nudges.turn_tool_calls += round.tool_calls.len();
                    let used_batch = round.tool_calls.iter().any(|tc| tc.name == "batch");
                    nudges.sequential_single_tool_rounds = Self::update_sequential_tool_rounds(
                        nudges.sequential_single_tool_rounds,
                        round.tool_calls.len(),
                        used_batch,
                    );
                    if nudges.sequential_single_tool_rounds
                        >= Self::SEQUENTIAL_TOOL_ROUNDS_BEFORE_BATCH_NUDGE
                    {
                        nudges.batch_nudge_pending = true;
                    }

                    if self
                        .execute_blocking_tools(
                            lease,
                            round,
                            assistant_message_id,
                            &tools,
                            &mut retries.consecutive_malformed_tool_rounds,
                            print_output,
                            trace,
                        )
                        .await?
                        .is_break()
                    {
                        break true;
                    }
                }
            }
        };

        // An early exit (cancel, migration) after a late continuation must not
        // drop the answer that was already final.
        if final_text.is_empty() {
            answered_before_interrupt.retain(|text| !text.trim().is_empty());
            final_text = answered_before_interrupt.join("\n\n");
        }
        Ok(CapturedTurn {
            text: final_text,
            interrupted,
        })
    }
}
