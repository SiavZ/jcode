//! Purpose: Route passive screen updates, SDK callbacks, input responses and client interaction requests.
//! Invariants: Validate SDK controls before acknowledging them. Callback results bypass the Agent mutex and approvals belong to the routing attachment.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_controls.rs
//! ├── crates/jcode-app-core/src/screen_context.rs
//! ├── crates/jcode-app-core/src/server/client_actions.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/comm_control.rs
//! ├── crates/jcode-app-core/src/server/debug.rs
//! ├── crates/jcode-app-core/src/turn_cancel_registry.rs
//! ├── crates/jcode-base/src/logging.rs
//! └── external: anyhow [runtime]
use super::*;

impl Connection<'_> {
    pub(super) async fn handle_client_control(&mut self, request: Request) {
        // Passive screen controls must not acquire the Agent mutex or enter
        // ordinary dispatch: idle observations never start a provider turn.
        if let Request::ScreenContext {
            id,
            session_id,
            action,
        } = request
        {
            let result = if session_id != self.client_session_id {
                Err(anyhow::anyhow!(
                    "Screen update belongs to a different session attachment"
                ))
            } else if matches!(action, protocol::ScreenContextAction::Disable)
                || tool::sdk::owns_jarvis(&self.client_session_id, &self.client_connection_id)
            {
                crate::screen_context::apply(
                    &self.client_session_id,
                    &self.client_connection_id,
                    action,
                )
            } else {
                Err(anyhow::anyhow!(
                    "Screen context requires the live Jarvis client owner"
                ))
            };
            let event = match result {
                Ok(()) => ServerEvent::Ack { id },
                Err(error) => ServerEvent::Error {
                    id,
                    message: error.to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            };
            self.send_event(event);
            return;
        }
        // SDK controls reply only after validation. Callback results must never
        // wait for the Agent mutex held by the turn awaiting that callback.
        let id = request.id();
        let response: anyhow::Result<ServerEvent> = match request {
            Request::ToolResult {
                call_id,
                output,
                error,
                ..
            } => tool::sdk::complete(
                &self.client_connection_id,
                &self.client_session_id,
                &call_id,
                output,
                error,
            )
            .map(|()| ServerEvent::Ack { id }),
            Request::ConfigureTools { tools, .. } => {
                if self.client_is_processing
                    || crate::turn_cancel_registry::has_active_turn(&self.client_session_id)
                {
                    Err(anyhow::anyhow!("Session is busy"))
                } else {
                    // Startup/catalog prewarming briefly owns this mutex too.
                    // That is not an active turn and must not reject client
                    // capabilities before the first user message.
                    let mut locked = self.agent.lock().await;
                    if crate::turn_cancel_registry::has_active_turn(&self.client_session_id) {
                        Err(anyhow::anyhow!("Session is busy"))
                    } else {
                        let result = locked.configure_sdk_tools(
                            &self.client_connection_id,
                            tools,
                            self.client_event_tx.clone(),
                        );
                        if result.is_ok() {
                            let jarvis_effort = locked.apply_jarvis_default_reasoning_effort();
                            // Queue the acknowledgment before releasing the session lock,
                            // so a second client cannot start a new-policy call first.
                            self.send_event(ServerEvent::Ack { id });
                            if let Some(effort) = jarvis_effort {
                                self.send_event(ServerEvent::ReasoningEffortChanged {
                                    id: 0,
                                    effort,
                                    model: None,
                                    error: None,
                                });
                            }
                            return;
                        }
                        result.map(|()| ServerEvent::Ack { id })
                    }
                }
            }
            Request::ListTools { .. } => {
                if let Ok(locked) = self.agent.try_lock() {
                    Ok(ServerEvent::Tools {
                        id,
                        tools: tool::sdk::wire_definitions(
                            locked.tool_definitions_for_debug().await,
                        ),
                    })
                } else {
                    Err(anyhow::anyhow!("Session is busy"))
                }
            }
            _ => unreachable!(),
        };
        let event = response.unwrap_or_else(|error| ServerEvent::Error {
            id,
            message: error.to_string(),
            retry_after_secs: None,
            server_resumes: false,
        });
        self.send_event(event);
    }

    pub(super) async fn dispatch_controls(&mut self, request: Request) -> Result<Dispatch> {
        match request {
            // Agent-to-agent communication
            Request::AgentRegister { id, .. }
            | Request::AgentCapabilities { id }
            | Request::AgentContext { id } => {
                self.send_event(ServerEvent::Done { id });
            }

            Request::StdinResponse {
                id,
                request_id,
                input,
            } => {
                handle_stdin_response(
                    id,
                    request_id,
                    input,
                    &self.stdin_responses,
                    &self.client_event_tx,
                )
                .await;
            }

            Request::SetToolApproval {
                id,
                enabled,
                full_access,
                checks_access,
            } => {
                // Routing the same session again keeps its open approvals.
                if let Some(session) = self
                    .tool_approval_session
                    .take_if(|routed| !enabled || *routed != self.client_session_id)
                {
                    if session == self.client_session_id {
                        tool::client_approval::stop_routing(&session, &self.stdin_req_tx);
                    } else {
                        tool::client_approval::unroute(&session, &self.stdin_req_tx);
                    }
                    self.tool_approvals.lock().await.clear();
                }
                let mut approvals = self.tool_approvals.lock().await;
                // This route names no access: an open check still asks for it.
                if full_access || !checks_access {
                    approvals.retain(|id, _| !id.starts_with("full-access-"));
                }
                if enabled {
                    tool::client_approval::route(
                        &self.client_session_id,
                        self.stdin_req_tx.clone(),
                        (full_access || !checks_access).then_some(full_access),
                    );
                    self.tool_approval_session = Some(self.client_session_id.clone());
                }
                let planning_mode = tool::policy::session_execution_mode(&self.client_session_id)
                    .mode
                    == tool::policy::SessionExecutionMode::Planning;
                self.send_event(ServerEvent::ToolApprovalState { id, planning_mode });
            }

            Request::ToolApprovalResponse {
                id,
                request_id,
                allow,
                defer,
            } => {
                if let Some(tx) = self.tool_approvals.lock().await.remove(&request_id)
                    && tx.send((!defer).then_some(allow)).is_err()
                {
                    crate::logging::debug("Tool approval receiver disconnected");
                }
                self.send_event(ServerEvent::Done { id });
            }

            Request::AskUserResponse {
                id,
                request_id,
                answers,
            } => {
                handle_ask_user_response(
                    id,
                    request_id,
                    answers,
                    &self.ask_user_responses,
                    &self.client_event_tx,
                )
                .await;
            }

            Request::NotifySession {
                id,
                session_id,
                message,
            } => {
                handle_notify_session(id, session_id, message, self.notify_context()).await;
            }

            Request::AppletAction {
                id,
                session_id,
                instance,
                action,
                state,
                source_key,
            } => {
                crate::server::client_actions::handle_applet_action(
                    id,
                    session_id,
                    instance,
                    action,
                    state,
                    source_key,
                    self.notify_context(),
                )
                .await;
            }

            Request::CloseApplet {
                id,
                session_id,
                instance,
            } => {
                crate::server::client_actions::handle_close_applet(
                    id,
                    session_id,
                    instance,
                    &self.client_event_tx,
                );
            }

            Request::Transcript {
                id,
                text,
                mode,
                session_id,
            } => {
                match crate::server::debug::inject_transcript(
                    id,
                    text,
                    mode,
                    session_id,
                    self.control.client_connections,
                    &self.client_debug_state,
                    self.control.swarm_members,
                )
                .await
                {
                    Ok(event) => {
                        self.send_event(event);
                    }
                    Err(error) => {
                        self.send_event(ServerEvent::Error {
                            id,
                            message: error.to_string(),
                            retry_after_secs: None,
                            server_resumes: false,
                        });
                    }
                }
            }

            Request::VoiceActivity {
                id,
                session_id,
                activity,
            } => {
                let event = crate::server::debug::forward_voice_activity(
                    id,
                    &session_id,
                    activity,
                    self.control.swarm_members,
                )
                .await;
                if let Err(error) = self.client_event_tx.send(event) {
                    crate::logging::debug(&format!(
                        "client disconnected before voice activity reply: {error}"
                    ));
                }
            }

            Request::InputShell { id, command } => {
                handle_input_shell(id, command, &self.agent, &self.client_event_tx);
            }

            // These are handled via channels, not direct requests from TUI
            Request::ClientDebugCommand { id, .. } => {
                handle_client_debug_command(id, &self.client_event_tx).await;
            }
            Request::ClientDebugResponse { id, output } => {
                handle_client_debug_response(id, output, &self.client_debug_response_tx);
            }

            _ => unreachable!("only control requests are dispatched here"),
        }
        Ok(Dispatch::Handled)
    }

    fn notify_context(&self) -> NotifySessionContext<'_> {
        NotifySessionContext {
            sessions: self.control.sessions,
            soft_interrupt_queues: self.control.soft_interrupt_queues,
            client_connections: self.control.client_connections,
            swarm_members: self.control.swarm_members,
            swarms_by_id: self.control.swarms_by_id,
            event_history: self.control.event_history,
            event_counter: self.control.event_counter,
            swarm_event_tx: self.control.swarm_event_tx,
            client_event_tx: &self.client_event_tx,
        }
    }
}
