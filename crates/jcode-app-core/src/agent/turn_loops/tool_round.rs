// Purpose: Execute the tool calls of a blocking round, reusing SDK results where present, publishing tool bus events and recording telemetry.
// Invariants: Repeated malformed rounds end the turn after a bounded correction, and soft interrupts are injected only after all tool results.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_loops/tool_round.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── external: std [runtime]
use super::*;
use crate::{terminal_eprintln as eprintln, terminal_print as print, terminal_println as println};

impl Agent {
    pub(super) async fn execute_blocking_tools(
        &mut self,
        mut round: StreamRound,
        assistant_message_id: Option<String>,
        tools: &[ToolDefinition],
        consecutive_malformed_tool_rounds: &mut u32,
        print_output: bool,
        trace: bool,
    ) -> Result<()> {
        // Execute tools and add results
        let mut malformed_calls: Vec<MalformedToolCallInfo> = Vec::new();
        let mut executed_valid_call = false;
        let mut tool_results_dirty = false;
        for tc in round.tool_calls {
            let message_id = assistant_message_id
                .clone()
                .unwrap_or_else(|| self.session.id.clone());

            if let Some(error_msg) = tc.validation_error() {
                malformed_calls.push(MalformedToolCallInfo {
                    name: tc.name.clone(),
                    error: error_msg.clone(),
                });
                logging::warn(&error_msg);
                Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                    session_id: self.session.id.clone(),
                    message_id: message_id.clone(),
                    tool_call_id: tc.id.clone(),
                    tool_name: tc.name.clone(),
                    status: ToolStatus::Error,
                    intent: tc.intent.clone(),
                    title: None,
                }));
                if print_output {
                    println!("\n  → {}", error_msg);
                }
                self.add_message(
                    Role::User,
                    vec![ContentBlock::ToolResult {
                        tool_use_id: tc.id,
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

            let is_native_tool = JCODE_NATIVE_TOOLS.contains(&tc.name.as_str());

            // Check if SDK already executed this tool
            if let Some((sdk_content, sdk_is_error)) = round.sdk_tool_results.remove(&tc.id) {
                // For native tools, ignore SDK errors and execute locally
                if is_native_tool && sdk_is_error {
                    if trace {
                        eprintln!(
                            "[trace] sdk_error_for_native_tool name={} id={}, executing locally",
                            tc.name, tc.id
                        );
                    }
                    // Fall through to local execution below
                } else {
                    if trace {
                        eprintln!(
                            "[trace] using_sdk_result name={} id={} is_error={}",
                            tc.name, tc.id, sdk_is_error
                        );
                    }
                    if print_output {
                        print!("\n  → ");
                        let preview = if sdk_content.len() > 200 {
                            format!("{}...", crate::util::truncate_str(&sdk_content, 200))
                        } else {
                            sdk_content.clone()
                        };
                        println!("{}", preview.lines().next().unwrap_or("(done via SDK)"));
                    }

                    Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                        session_id: self.session.id.clone(),
                        message_id: message_id.clone(),
                        tool_call_id: tc.id.clone(),
                        tool_name: tc.name.clone(),
                        status: if sdk_is_error {
                            ToolStatus::Error
                        } else {
                            ToolStatus::Completed
                        },
                        intent: tc.intent.clone(),
                        title: None,
                    }));

                    self.add_message(
                        Role::User,
                        vec![ContentBlock::ToolResult {
                            tool_use_id: tc.id,
                            content: sdk_content,
                            is_error: if sdk_is_error { Some(true) } else { None },
                        }],
                    );
                    tool_results_dirty = true;
                    continue;
                }
            }

            // SDK didn't execute this tool, run it locally
            if print_output {
                print!("\n  → ");
                io::stdout().flush()?;
            }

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
            Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                session_id: self.session.id.clone(),
                message_id: message_id.clone(),
                tool_call_id: tc.id.clone(),
                tool_name: tc.name.clone(),
                status: ToolStatus::Running,
                intent: tc.intent.clone(),
                title: None,
            }));

            logging::info(&format!("Tool starting: {}", tc.name));
            let tool_start = Instant::now();

            // Publish status for TUI to show during Task execution
            Bus::global().publish(BusEvent::SubagentStatus(SubagentStatus {
                session_id: self.session.id.clone(),
                status: format!("running {}", tc.name),
                model: Some(self.provider.model()),
            }));

            let result = crate::agent::turn_streaming_mpsc::execute_with_background(
                self.registry.clone(),
                tc.name.clone(),
                tc.input.clone(),
                ctx,
            )
            .await;
            crate::telemetry::record_tool_call();
            self.unlock_tools_if_needed(&tc.name);
            let tool_elapsed = tool_start.elapsed();
            logging::info(&format!(
                "Tool finished: {} in {:.2}s",
                tc.name,
                tool_elapsed.as_secs_f64()
            ));

            match result {
                Ok(output) => {
                    let output = cap_tool_output_for_history(&tc.name, output);
                    Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                        session_id: self.session.id.clone(),
                        message_id: message_id.clone(),
                        tool_call_id: tc.id.clone(),
                        tool_name: tc.name.clone(),
                        status: ToolStatus::Completed,
                        intent: tc.intent.clone(),
                        title: output.title.clone(),
                    }));

                    if trace {
                        eprintln!(
                            "[trace] tool_exec_done name={} id={}\n{}",
                            tc.name, tc.id, output.output
                        );
                    }
                    if print_output {
                        let preview = if output.output.len() > 200 {
                            format!("{}...", crate::util::truncate_str(&output.output, 200))
                        } else {
                            output.output.clone()
                        };
                        println!("{}", preview.lines().next().unwrap_or("(done)"));
                    }

                    let blocks = tool_output_to_content_blocks(tc.id, output);
                    self.add_message_with_duration(
                        Role::User,
                        blocks,
                        Some(tool_elapsed.as_millis() as u64),
                    );
                    tool_results_dirty = true;
                }
                Err(e) => {
                    crate::telemetry::record_tool_failure();
                    Bus::global().publish(BusEvent::ToolUpdated(ToolEvent {
                        session_id: self.session.id.clone(),
                        message_id: message_id.clone(),
                        tool_call_id: tc.id.clone(),
                        tool_name: tc.name.clone(),
                        status: ToolStatus::Error,
                        intent: tc.intent.clone(),
                        title: None,
                    }));

                    let error_msg = format!("Error: {}", e);
                    if trace {
                        eprintln!(
                            "[trace] tool_exec_error name={} id={} {}",
                            tc.name, tc.id, error_msg
                        );
                    }
                    if print_output {
                        println!("{}", error_msg);
                    }
                    self.add_message_with_duration(
                        Role::User,
                        vec![ContentBlock::ToolResult {
                            tool_use_id: tc.id,
                            content: error_msg,
                            is_error: Some(true),
                        }],
                        Some(tool_elapsed.as_millis() as u64),
                    );
                    tool_results_dirty = true;
                }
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
        // retrying the same malformed round forever.
        self.handle_malformed_tool_round(
            &malformed_calls,
            executed_valid_call,
            consecutive_malformed_tool_rounds,
            tools,
        )?;

        if print_output {
            println!();
        }

        // Check for soft interrupts (e.g. Telegram messages) and inject them for the next turn
        let injected = self.inject_soft_interrupts();
        if !injected.is_empty() {
            let total_chars: usize = injected.iter().map(|item| item.content.len()).sum();
            logging::info(&format!(
                "Soft interrupt injected into headless turn ({} message(s), {} chars)",
                injected.len(),
                total_chars
            ));
        }

        Ok(())
    }
}
