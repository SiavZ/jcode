// Purpose: Execute a client round of tool calls with urgent-abort checks, background handoff, reload interruption and client tool events.
// Invariants: Every tool_use receives a tool_result even when skipped or interrupted, and non-urgent interrupts wait until all tools finish.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/running_tool_registry.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

impl Agent {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_client_tools(
        &mut self,
        mut round: StreamRound,
        assistant_message_id: Option<String>,
        tools: &[ToolDefinition],
        consecutive_malformed_tool_rounds: &mut u32,
        event_tx: &BatchingSender,
        inline_output_tap: bool,
        trace: bool,
    ) -> Result<std::ops::ControlFlow<()>> {
        // Execute tools and add results
        let tool_count = round.tool_calls.len();
        let mut malformed_calls: Vec<MalformedToolCallInfo> = Vec::new();
        let mut executed_valid_call = false;
        let mut tool_results_dirty = false;
        for tool_index in 0..tool_count {
            if self.is_graceful_shutdown() {
                self.checkpoint_stopped_tools()?;
                return Ok(std::ops::ControlFlow::Break(()));
            }
            // === INJECTION POINT C (before): Check for urgent abort before each tool (except first) ===
            // Never start dependent calls concurrently with a handed-off tool.
            if tool_index > 0
                && (self.has_urgent_interrupt() || has_user_prompt(&self.soft_interrupt_queue))
            {
                crate::telemetry::record_user_cancelled();
                // Add tool_results for all remaining skipped tools to maintain valid history
                for skipped_tc in &round.tool_calls[tool_index..] {
                    self.add_message(
                        Role::User,
                        vec![ContentBlock::ToolResult {
                            tool_use_id: skipped_tc.id.clone(),
                            content: "[Skipped: user interrupted]".to_string(),
                            is_error: Some(true),
                        }],
                    );
                }
                let tools_remaining = tool_count - tool_index;
                let injected = self.inject_soft_interrupts()?;
                if !injected.is_empty() {
                    for event in
                        Self::build_soft_interrupt_events(injected, "C", Some(tools_remaining))
                    {
                        send_turn_event(event_tx, event);
                    }
                    // Add note about skipped tools for the AI
                    self.add_message(
                        Role::User,
                        vec![ContentBlock::Text {
                            text: format!(
                                "[User interrupted: {} remaining tool(s) skipped]",
                                tools_remaining
                            ),
                            cache_control: None,
                        }],
                    );
                }
                self.persist_session_best_effort("streamed tool output");
                break; // Skip remaining tools
            }
            let tc = &round.tool_calls[tool_index];

            let message_id = assistant_message_id
                .clone()
                .unwrap_or_else(|| self.session.id.clone());

            if let Some(error_msg) = tc.validation_error() {
                malformed_calls.push(MalformedToolCallInfo {
                    name: tc.name.clone(),
                    error: error_msg.clone(),
                });
                logging::warn(&error_msg);
                send_turn_event(
                    event_tx,
                    ServerEvent::ToolDone {
                        id: tc.id.clone(),
                        name: tc.name.clone(),
                        output: error_msg.clone(),
                        error: Some(error_msg.clone()),
                    },
                );
                self.add_message(
                    Role::User,
                    vec![ContentBlock::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: error_msg,
                        is_error: Some(true),
                    }],
                );
                tool_results_dirty = true;
                continue;
            }

            // A call that passed validation is genuinely valid even if
            // the tool itself later fails: it resets the malformed-round
            // bound in handle_malformed_tool_round below.
            executed_valid_call = true;
            self.validate_tool_allowed(&tc.name)?;

            let ctx = ToolContext {
                session_id: self.session.id.clone(),
                message_id: message_id.clone(),
                tool_call_id: tc.id.clone(),
                working_dir: self.working_dir().map(PathBuf::from),
                stdin_request_tx: self.stdin_request_tx.clone(),
                graceful_shutdown_signal: Some(self.graceful_shutdown.clone()),
                execution_mode: ToolExecutionMode::AgentTurn,
            };

            if trace {
                eprintln!("[trace] tool_exec_start name={} id={}", tc.name, tc.id);
            }

            logging::info(&format!("Tool starting: {}", tc.name));
            crate::session_metrics::record_activity(&self.session.id);
            if inline_output_tap {
                // Surface the tool execution on the coordinator's inline
                // viewport immediately: workers spend most wall-clock time
                // here, where no assistant text streams.
                self.inline_tail.start_tool(&tc.name, &tc.input);
                self.publish_inline_tail();
            }
            let tool_start = Instant::now();

            let foreground = tool_handoff::requires_receipt(self.session_id(), &tc.name);
            // Spawn independently so eligible automatic and Alt+B handoffs keep it running.
            let registry_clone = self.registry.clone();
            let tool_name_for_spawn = tc.name.clone();
            let tool_input_for_spawn = tc.input.clone();
            let handoff = Arc::new(crate::background::ToolHandoff::default());
            let requested_handoff = handoff.request_signal();
            let tool_handle = crate::runtime_activity::spawn_session(
                &self.session.id,
                handoff.scope(crate::tool::inline_html::for_call(
                    &self.session.id,
                    &tc.name,
                    async move {
                        registry_clone
                            .execute(&tool_name_for_spawn, tool_input_for_spawn, ctx)
                            .await
                    },
                )),
            )
            .ok_or_else(|| anyhow::anyhow!("Session transfer in progress; tool not accepted"))?;

            // Reset background signal before waiting
            self.background_tool_signal.reset();

            // A caller-side handoff cannot acknowledge a pending external effect.
            let bg_signal = self.background_tool_signal.clone();
            let shutdown_signal = self.graceful_shutdown.clone();
            let foreground_budget = tool_handoff::foreground_budget();
            let allow_background = !foreground && auto_background_allowed(&tc.name, &tc.input);
            let waiting = !foreground && tool_handoff::is_bg_wait(&tc.name, &tc.input);
            let resolved = Registry::resolve_tool_name_for_session(&self.session.id, &tc.name);
            let allow_reload_handoff =
                resolved == "bash" && !crate::tool::sdk::custom(&self.session.id, resolved);
            let tool_result;
            let mut automatic_background = false;
            let mut prompt_background = false;
            let mut tool_handle = tokio_util::task::AbortOnDropHandle::new(tool_handle);
            let running_tool_guard = (!foreground).then(|| {
                crate::running_tool_registry::register(self.session_id(), &tc.id, &tc.name)
            });
            tokio::select! {
                biased;
                res = &mut tool_handle => {
                    tool_result = Some(tool_handoff::joined_tool(res));
                }
                _ = shutdown_signal.notified(), if foreground => {
                    tool_handle.abort();
                    tool_result = Some(Err(crate::tool::remote_exec::UnknownToolOutcome::new(
                        "Tool wait interrupted before its receipt arrived."
                    ).into()));
                }
                automatic = async { tokio::select! {
                    automatic = wait_for_tool_handoff(&bg_signal, &shutdown_signal, &handoff, allow_background, foreground_budget) => automatic,
                    _ = requested_handoff.notified() => true,
                }}, if !foreground => {
                    automatic_background = automatic;
                    if self.is_graceful_shutdown() && allow_reload_handoff {
                        tool_result = match tokio::time::timeout(
                            Duration::from_millis(750),
                            &mut tool_handle,
                        )
                        .await
                        {
                            Ok(res) => Some(tool_handoff::joined_tool(res)),
                            Err(_) => None,
                        };
                    } else {
                        tool_result = None;
                    }
                }
                _ = tool_handoff::user_prompt(self.session_id(), &self.soft_interrupt_queue), if allow_background || waiting => {
                    if allow_background {
                        prompt_background = true;
                        tool_result = None;
                    } else {
                        tool_result = Some(Ok(tool_handoff::stop_wait(&tool_handle)));
                    }
                }
            };
            drop(running_tool_guard);

            self.unlock_tools_if_needed(&tc.name);
            let tool_elapsed = tool_start.elapsed();
            crate::session_metrics::record_activity(&self.session.id);

            if let Some(result) = tool_result {
                // Normal tool completion
                logging::info(&format!(
                    "Tool finished: {} in {:.2}s",
                    tc.name,
                    tool_elapsed.as_secs_f64()
                ));
                if inline_output_tap {
                    // Update the tool marker in place with duration/error.
                    self.inline_tail
                        .finish_tool(tool_elapsed.as_secs_f64(), result.is_err());
                    self.publish_inline_tail();
                }

                match result {
                    Ok(output) => {
                        let output = cap_tool_output_for_history(&tc.name, output);
                        send_turn_event(
                            event_tx,
                            ServerEvent::ToolDone {
                                id: tc.id.clone(),
                                name: tc.name.clone(),
                                output: output.output.clone(),
                                error: None,
                            },
                        );

                        let side_pane_images =
                            tool_output_side_pane_images(&tc.id, &tc.name, &tc.input, &output);
                        if !side_pane_images.is_empty() {
                            logging::info(&format!(
                                "SidePaneImages: emitting {} image(s) from tool '{}' (session={})",
                                side_pane_images.len(),
                                tc.name,
                                self.session.id
                            ));
                            send_turn_event(
                                event_tx,
                                ServerEvent::SidePaneImages {
                                    session_id: self.session.id.clone(),
                                    images: side_pane_images,
                                },
                            );
                        }

                        let blocks = tool_output_to_content_blocks(tc.id.clone(), output);
                        self.add_message_with_duration(
                            Role::User,
                            blocks,
                            Some(tool_elapsed.as_millis() as u64),
                        );
                        tool_results_dirty = true;
                    }
                    Err(mut e) => {
                        let (error_msg, blocks) = tool_error_result(&tc.id, &mut e);
                        send_turn_event(
                            event_tx,
                            ServerEvent::ToolDone {
                                id: tc.id.clone(),
                                name: tc.name.clone(),
                                output: error_msg,
                                error: Some(format!("Error: {e}")),
                            },
                        );

                        self.add_message_with_duration(
                            Role::User,
                            blocks,
                            Some(tool_elapsed.as_millis() as u64),
                        );
                        if e.is::<crate::tool::remote_exec::UnknownToolOutcome>() {
                            self.checkpoint_stopped_tools()?;
                            return Err(e);
                        }
                        tool_results_dirty = true;
                    }
                }
            } else if self.is_graceful_shutdown() {
                // Server reload - abort tool and save interrupted result
                logging::info(&format!(
                    "Tool '{}' interrupted by server reload after {:.1}s",
                    tc.name,
                    tool_elapsed.as_secs_f64()
                ));
                tool_handle.abort();

                // For selfdev reload and wait-like tools, the interruption is expected:
                // selfdev initiated the restart, while wait-like tools should be resumed
                // after reload rather than treated as failed work.
                let (interrupted_msg, is_error) =
                    reload_interrupted_tool_result(tc, tool_elapsed.as_secs_f64());

                send_turn_event(
                    event_tx,
                    ServerEvent::ToolDone {
                        id: tc.id.clone(),
                        name: tc.name.clone(),
                        output: interrupted_msg.clone(),
                        error: if is_error {
                            Some("interrupted by reload".to_string())
                        } else {
                            None
                        },
                    },
                );

                self.add_message_with_duration(
                    Role::User,
                    vec![ContentBlock::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: interrupted_msg,
                        is_error: Some(is_error),
                    }],
                    Some(tool_elapsed.as_millis() as u64),
                );
                self.session.save()?;

                // Add results for any remaining tools too
                for remaining_tc in &round.tool_calls[(tool_index + 1)..] {
                    self.add_message(
                        Role::User,
                        vec![ContentBlock::ToolResult {
                            tool_use_id: remaining_tc.id.clone(),
                            content: "[Skipped - server reloading]".to_string(),
                            is_error: Some(true),
                        }],
                    );
                }
                self.session.save()?;
                return Ok(std::ops::ControlFlow::Break(()));
            } else {
                // Budget expired, Alt+B, or an ASAP prompt arrived.
                logging::info(&format!(
                    "Tool '{}' moved to background after {:.1}s",
                    tc.name,
                    tool_elapsed.as_secs_f64()
                ));

                let (notify, wake) =
                    tool_handoff::handoff_delivery(&self.session.id, &tc.name, &tc.input);
                let bg_info = crate::background::global()
                    .adopt_handoff(
                        Some(handoff),
                        Registry::resolve_tool_name_for_session(&self.session.id, &tc.name),
                        tool_handoff::handoff_display_name(&tc.input),
                        &self.session.id,
                        notify,
                        wake,
                        tool_handle.detach(),
                    )
                    .await;

                let reason = if prompt_background {
                    tool_handoff::PROMPT_REASON.to_string()
                } else if automatic_background {
                    // An explicit shell deadline can hand off before the budget.
                    tool_handoff::automatic_handoff_reason(if foreground_budget.is_zero() {
                        tool_elapsed
                    } else {
                        foreground_budget.min(tool_elapsed)
                    })
                } else {
                    "by the user".to_string()
                };
                let bg_msg = format!(
                    "Tool '{}' was moved to background {} (task_id: {}).\n\n{}\n{}",
                    tc.name,
                    reason,
                    bg_info.task_id,
                    crate::tool::background_delivery_notice(wake),
                    crate::tool::BACKGROUND_WAIT_GUIDANCE
                );

                send_turn_event(
                    event_tx,
                    ServerEvent::ToolDone {
                        id: tc.id.clone(),
                        name: tc.name.clone(),
                        output: bg_msg.clone(),
                        error: None,
                    },
                );

                self.add_message_with_duration(
                    Role::User,
                    vec![ContentBlock::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: bg_msg,
                        is_error: None,
                    }],
                    Some(tool_elapsed.as_millis() as u64),
                );
                self.session.save()?;

                self.background_tool_signal.reset();
            }
        }

        if tool_results_dirty {
            self.session.save()?;
        }

        if !round.generated_image_contexts.is_empty() {
            for blocks in round.generated_image_contexts.drain(..) {
                self.add_message(Role::User, blocks);
            }
            self.session.save()?;
        }

        // Bounded recovery for repeated malformed tool calls (e.g. a
        // model emitting null arguments): correct with the expected
        // schema, then end the turn with an actionable error instead of
        // retrying the same malformed round forever. Mirrors the blocking
        // loop (turn_loops.rs) via the shared helper.
        self.handle_malformed_tool_round(
            &malformed_calls,
            executed_valid_call,
            consecutive_malformed_tool_rounds,
            tools,
        )?;

        Ok(std::ops::ControlFlow::Continue(()))
    }
}
