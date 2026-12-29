//! Purpose: Start messages and agent tasks and route soft interrupts to the current turn or a newly claimed turn.
//! Invariants: Keep turn leases and processing ownership on the connection. Announce accepted turns only and preserve queue receipts and cancellation IDs.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_turns.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_runtime_types.rs
//! ├── crates/jcode-app-core/src/server/reload_recovery.rs
//! ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
//! ├── crates/jcode-app-core/src/server/request_watchdog.rs
//! ├── crates/jcode-app-core/src/server/state.rs
//! ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
//! ├── crates/jcode-app-core/src/turn_cancel_registry.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-message-types/src/lib.rs
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
use super::*;
use crate::server::usage_limit_resume::has_pending_resume;

impl Connection<'_> {
    pub(super) async fn dispatch_turns(&mut self, request: Request) -> Result<Dispatch> {
        match request {
            Request::Message {
                jarvis_voice,
                id,
                content,
                images,
                system_reminder,
                active_skill,
                no_reply,
                typed,
            } => {
                // The terminal the user types in is the one to ask.
                tool::ask_user_route::touch(&self.client_connection_id);
                if no_reply {
                    self.account_retry = Default::default();
                    append_context_message(
                        id,
                        &content,
                        images,
                        &self.client_session_id,
                        self.client_is_processing,
                        &self.agent,
                        &self.client_event_tx,
                    )
                    .await;
                    return Ok(Dispatch::Next);
                }
                // A forwarded wake whose output a turn already showed, or that
                // reached a provider other than its own, has nothing to adopt.
                // One for a turn parked on a usage limit waits for that turn.
                if images.is_empty()
                    && self
                        .session_control
                        .provider_handle()
                        .is_some_and(|p| p.is_stale_wake(&content))
                {
                    self.send_event(ServerEvent::Done { id });
                    return Ok(Dispatch::Next);
                }
                if images.is_empty() && queue_wake_for_parked_turn(&self.session_control, &content)
                {
                    // The turn may have ended and drained between the check
                    // and the enqueue; this drain waits for its release.
                    spawn_queue_drain(
                        &self.client_session_id,
                        &self.agent,
                        &self.control.swarm_status(),
                    );
                    self.send_event(ServerEvent::Done { id });
                    return Ok(Dispatch::Next);
                }
                // The user's message supersedes a server-initiated turn that
                // is waiting for a usage-limit reset. Cancellation only wakes
                // that turn's task; it still holds the turn lease until it is
                // polled and drops it. Wait for the release before claiming,
                // or `start_processing_message` races the stale lease and
                // rejects the user's message with "Already processing a
                // message". Bounded, so an unrelated held turn cannot hang us.
                // A wake is Claude Code's own follow-up; it never supersedes.
                // The turn is claimed as the old one releases, so an automatic
                // turn cannot take the agent before this message does.
                let mut claimed = None;
                // Nor does a continuation that already ran.
                let replay = (content.trim().is_empty() && images.is_empty())
                    .then(|| {
                        client_processing::replay_of(
                            &self.client_session_id,
                            system_reminder.as_deref()?,
                        )
                    })
                    .flatten()
                    .filter(|replay| replay.rest.is_none());
                // Neither answer needs the lease, which a parked turn holds until its reset.
                if let Some(replay) = &replay
                    && (replay.superseded || has_pending_resume(&self.client_session_id))
                {
                    self.send_event(shutdown::replay_end(replay.superseded, id));
                    return Ok(Dispatch::Next);
                }
                let replacement =
                    if replay.is_some() || jcode_message_types::is_provider_wake(&content) {
                        None
                    } else {
                        crate::server::usage_limit_resume::cancel_pending_resume_for_replacement(
                            &self.client_session_id,
                        )
                    };
                if replacement.is_some() {
                    let release = self.agent.lock().await.turn_release_signal();
                    match tokio::time::timeout(std::time::Duration::from_secs(5), release.claim())
                        .await
                    {
                        Ok(Ok(lease)) => claimed = Some(lease),
                        _ => crate::logging::warn(&format!(
                            "Timed out waiting for the superseded turn to release before session {}'s message; the claim may be rejected",
                            self.client_session_id
                        )),
                    }
                }
                if !self.client_is_processing {
                    // A live resume cannot replace stdin routing while the old
                    // turn owns the agent. Restore it when this client starts a
                    // later turn, without reviving any disconnected prompt.
                    if self.continue_on_disconnect
                        && let Ok(mut locked) = self.agent.try_lock()
                    {
                        locked.set_stdin_request_tx(self.stdin_req_tx.clone());
                    }
                }
                let peer_content = content.clone();
                let accepted = start_processing_message_with_lease(
                    self.control.sessions,
                    Some(&mut self.account_retry),
                    ProcessingMessage {
                        inline_html: crate::tool::inline_html::advertised(
                            self.connection_client_name.as_deref(),
                        ),
                        jarvis_voice,
                        id,
                        content,
                        images,
                        system_reminder,
                        active_skill,
                        server_failover: self.supports_server_failover,
                        typed,
                    },
                    &self.client_session_id,
                    &mut ProcessingState {
                        client_is_processing: &mut self.client_is_processing,
                        message_id: &mut self.processing_message_id,
                        session_id: &mut self.processing_session_id,
                        task: &mut self.processing_task,
                    },
                    &self.agent,
                    &self.client_event_tx,
                    &self.processing_done_tx,
                    self.active_terminal_env.clone(),
                    &self.control.swarm_status(),
                    claimed,
                    Some((&self.client_connection_id, None)),
                    replacement,
                )
                .await;
                // Other windows attached to this session only see the turn's
                // stream events, never the message that started it. Tell them
                // so the prompt (or auto-poke notice) shows up everywhere.
                // Input reused across an account switch was already shown:
                // only tag the turn.
                if let Some((turn, reused_input)) = accepted {
                    crate::server::state::announce_peer_turn(
                        self.control.swarm_members,
                        &self.client_session_id,
                        &self.client_connection_id,
                        if reused_input {
                            String::new()
                        } else {
                            peer_content
                        },
                        jarvis_voice,
                        turn,
                    )
                    .await;
                }
            }
            Request::SoftInterrupt {
                jarvis_voice,
                id,
                content,
                images,
                urgent,
                client_id,
            } => {
                // A soft interrupt has somewhere to go only while a turn is
                // active. When the session is idle, queueing it would strand
                // the user's prompt until an unrelated future message starts
                // a turn. Claim the idle session and process it as the next
                // user message instead. The connection-map claim is atomic
                // with the cross-client busy check, so two attachments cannot
                // both decide that the same session is idle.
                let start_idle_turn = {
                    let mut connections = self.control.client_connections.write().await;
                    let active_turn_registered =
                        crate::turn_cancel_registry::has_active_turn(&self.client_session_id)
                            || self
                                .control
                                .sessions
                                .turn_observer(&self.client_session_id)
                                .is_some_and(|observer| observer.snapshot().1.is_some());
                    let session_connection_busy = connections.values().any(|info| {
                        info.session_id == self.client_session_id && info.is_processing
                    });
                    let start = should_start_idle_soft_interrupt(
                        self.client_is_processing,
                        active_turn_registered,
                        session_connection_busy,
                    );
                    if start && let Some(info) = connections.get_mut(&self.client_connection_id) {
                        info.is_processing = true;
                    }
                    start
                };
                if start_idle_turn {
                    self.send_event(ServerEvent::Ack { id });
                    let accepted_content = content.clone();
                    let accepted = start_processing_message_with_lease(
                        self.control.sessions,
                        None,
                        ProcessingMessage {
                            inline_html: crate::tool::inline_html::advertised(
                                self.connection_client_name.as_deref(),
                            ),
                            jarvis_voice,
                            id,
                            content,
                            images,
                            system_reminder: None,
                            active_skill: None,
                            server_failover: self.supports_server_failover,
                            typed: None,
                        },
                        &self.client_session_id,
                        &mut ProcessingState {
                            client_is_processing: &mut self.client_is_processing,
                            message_id: &mut self.processing_message_id,
                            session_id: &mut self.processing_session_id,
                            task: &mut self.processing_task,
                        },
                        &self.agent,
                        &self.client_event_tx,
                        &self.processing_done_tx,
                        self.active_terminal_env.clone(),
                        &self.control.swarm_status(),
                        None,
                        Some((
                            &self.client_connection_id,
                            Some(ServerEvent::SoftInterruptInjected {
                                content: accepted_content.clone(),
                                display_role: jarvis_voice.then(|| "jarvis_user".to_owned()),
                                point: "turn_start".to_string(),
                                tools_skipped: None,
                                client_ids: client_id.into_iter().collect(),
                            }),
                        )),
                        None,
                    )
                    .await;
                    // Ack only confirms receipt, not injection. TUI callers
                    // have no SDK client_id, but still retain a queued preview
                    // until this pickup event. Publish only after acceptance:
                    // a rejected prompt must remain recoverable by its caller.
                    if let Some((turn, _)) = accepted {
                        // The other windows learn whose turn this is, as for a message.
                        crate::server::state::announce_peer_turn(
                            self.control.swarm_members,
                            &self.client_session_id,
                            &self.client_connection_id,
                            accepted_content,
                            jarvis_voice,
                            turn,
                        )
                        .await;
                    }
                    if !self.client_is_processing {
                        let mut connections = self.control.client_connections.write().await;
                        if let Some(info) = connections.get_mut(&self.client_connection_id) {
                            info.is_processing = false;
                        }
                    }
                } else {
                    queue_soft_interrupt(
                        id,
                        content,
                        images,
                        urgent,
                        jarvis_voice,
                        client_id,
                        &self.session_control,
                        &self.client_event_tx,
                    );
                }
            }
            Request::CancelSoftInterrupts { id, client_ids } => match client_ids {
                Some(client_ids) => cancel_soft_interrupts_by_id(
                    id,
                    &self.client_session_id,
                    &client_ids,
                    &self.session_control,
                    &self.client_event_tx,
                ),
                None => clear_soft_interrupts(
                    id,
                    &self.client_session_id,
                    &self.session_control,
                    &self.client_event_tx,
                ),
            },
            Request::BackgroundTool { id } => {
                move_tool_to_background(id, &self.session_control, &self.client_event_tx);
            }
            Request::AgentTask { id, task, .. } => {
                // Run it as this connection's turn: the request loop keeps
                // reading ask_user answers and cancels, and disconnect cleanup
                // owns the task like any other turn. Another connection's turn
                // may hold the Agent; refuse rather than wait for it here.
                if !self.client_is_processing
                    && reject_if_agent_busy_for_request(
                        id,
                        "agent_task",
                        &self.client_session_id,
                        self.client_is_processing,
                        &self.agent,
                        &self.client_event_tx,
                    )
                {
                    return Ok(Dispatch::Next);
                }
                let accepted = start_processing_message(
                    self.control.sessions,
                    None,
                    ProcessingMessage {
                        inline_html: crate::tool::inline_html::advertised(
                            self.connection_client_name.as_deref(),
                        ),
                        jarvis_voice: false,
                        id,
                        content: task,
                        images: Vec::new(),
                        system_reminder: None,
                        active_skill: None,
                        server_failover: false,
                        typed: None,
                    },
                    &self.client_session_id,
                    &mut ProcessingState {
                        client_is_processing: &mut self.client_is_processing,
                        message_id: &mut self.processing_message_id,
                        session_id: &mut self.processing_session_id,
                        task: &mut self.processing_task,
                    },
                    &self.agent,
                    &self.client_event_tx,
                    &self.processing_done_tx,
                    self.active_terminal_env.clone(),
                    &self.control.swarm_status(),
                )
                .await;
                if let Some((turn, _)) = accepted {
                    // Tag only: other clients leave this turn's approvals to this one.
                    crate::server::state::announce_peer_turn(
                        self.control.swarm_members,
                        &self.client_session_id,
                        &self.client_connection_id,
                        String::new(),
                        false,
                        turn,
                    )
                    .await;
                }
            }

            _ => unreachable!("only turn requests are dispatched here"),
        }
        Ok(Dispatch::Handled)
    }
}
