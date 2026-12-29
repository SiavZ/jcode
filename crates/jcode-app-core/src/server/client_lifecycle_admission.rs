//! Purpose: Sequence request admission, cancellation, acknowledgment and attachment refresh.
//! Invariants: Reconcile completions before admission. Cancel bypasses the writer and queued interrupts defer their receipt until enqueue succeeds. Keep the reservation through dispatch or transfer it to spawned work.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_admission.rs
//! ├── crates/jcode-app-core/src/mobile_push.rs
//! ├── crates/jcode-app-core/src/server/account_startup.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_controls.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_dispatch.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_logging.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_session.rs
//! ├── crates/jcode-app-core/src/server/client_subscribe_context.rs
//! ├── crates/jcode-app-core/src/server/reload_recovery_turns.rs
//! ├── crates/jcode-app-core/src/server/request_watchdog.rs
//! ├── crates/jcode-app-core/src/stream_batching.rs
//! ├── crates/jcode-base/src/logging.rs
//! └── crates/jcode-base/src/runtime_activity.rs
use super::*;

impl Connection<'_> {
    fn request_fields<'a>(
        &'a self,
        phase: &'static str,
        request_id: u64,
        request_kind: &'a str,
        line_bytes: usize,
    ) -> ServerRequestLifecycleFields<'a> {
        ServerRequestLifecycleFields {
            phase,
            request_id,
            request_kind,
            client_session_id: &self.client_session_id,
            client_connection_id: &self.client_connection_id,
            client_instance_id: self.current_client_instance_id.as_deref(),
            client_is_processing: self.client_is_processing,
            message_id: self.processing_message_id,
            processing_session_id: self.processing_session_id.as_deref(),
            line_bytes,
        }
    }

    pub(super) async fn handle_request(
        &mut self,
        mut request: Request,
        line: &str,
        is_initial_request: bool,
    ) -> Result<ControlFlow<()>> {
        // A focus report only updates this connection's flag. It takes no
        // admission reservation and gets no Ack: it exists to remove wakeups.
        if let Request::ClientFocus {
            focused, hidden, ..
        } = &request
        {
            crate::stream_batching::set_connection_focus(
                &self.client_connection_id,
                &self.client_session_id,
                *focused,
                *hidden,
            );
            return Ok(ControlFlow::Continue(()));
        }
        crate::server::account_startup::attachment_request(
            &request,
            self.client_subscribed,
            &self.startup_accounts,
            &self.cli_accounts,
        );
        let request_decoded_at = Instant::now();
        // Direct input wins the biased select above. A client may already have
        // observed Done/Error while this actor still holds the finished turn's
        // state. Completion is enqueued before the terminal event, so drain it
        // before any request (especially Message/SoftInterrupt) inspects that
        // state. Keep streaming terminal events on their ordered fanout channel.
        reconcile_processing_completions(
            None,
            &mut self.processing_done_rx,
            &mut ProcessingState {
                client_is_processing: &mut self.client_is_processing,
                message_id: &mut self.processing_message_id,
                session_id: &mut self.processing_session_id,
                task: &mut self.processing_task,
            },
            &self.client_connection_id,
            self.control.client_connections,
            &self.control.swarm_status(),
        )
        .await;
        // Reserve before Ack or any session mutation, not just when the turn
        // eventually polls. Upgrade requests themselves must not reserve work.
        let mut activity = if matches!(&request, Request::UpgradeRuntime { .. }) {
            None
        } else {
            // Requests that keep this connection's session identity are owned
            // by that session, so they never block transfers of unrelated
            // sessions. Identity-changing requests stay globally owned.
            let identity_change = !self.client_subscribed
                || matches!(
                    &request,
                    Request::Subscribe { .. }
                        | Request::ResumeSession { .. }
                        | Request::ResumeAllSessions { .. }
                        | Request::Clear { .. }
                );
            let gate = crate::runtime_activity::global();
            let activity = if identity_change || self.client_session_id.trim().is_empty() {
                gate.try_enter()
            } else {
                gate.try_enter_session(&self.client_session_id)
            };
            match activity {
                Ok(activity) => Some(activity),
                Err(error) => {
                    self.send_event(ServerEvent::Error {
                        server_resumes: false,
                        id: request.id(),
                        message: error.to_string(),
                        retry_after_secs: None,
                    });
                    return Ok(ControlFlow::Continue(()));
                }
            }
        };
        // The first request now owns its admission reservation. Setup can stop
        // holding its own without leaving a registration-to-dispatch gap.
        drop(self.initialization_activity.take());
        let request_id = request.id();
        let request_kind = request_type_from_line(line);
        let request_lifecycle_logged = !request_type_is_read_only(&request_kind);
        let request_lifecycle_start = Instant::now();
        let _request_watchdog = RequestHandlerWatchdog::spawn(RequestHandlerWatchdogContext {
            request_id,
            request_kind: request_kind.clone(),
            client_session_id: self.client_session_id.clone(),
            client_connection_id: self.client_connection_id.clone(),
            client_instance_id: self.current_client_instance_id.clone(),
            client_is_processing: self.client_is_processing,
            message_id: self.processing_message_id,
            processing_session_id: self.processing_session_id.clone(),
            line_bytes: line.len(),
            lifecycle_logged: request_lifecycle_logged,
        });
        if request_lifecycle_logged {
            let mut fields = server_request_lifecycle_fields(self.request_fields(
                "received",
                request_id,
                &request_kind,
                line.len(),
            ));
            fields.extend(request_payload_summary(&request_kind, line));
            crate::logging::event_info("SERVER_REQUEST_LIFECYCLE", fields);
        }
        if let Some(fields) = interrupt_request_log_fields(
            &request,
            &self.client_session_id,
            self.client_is_processing,
            self.processing_message_id,
            self.processing_task.is_some(),
            line.len(),
        ) {
            crate::logging::info(&format!("SERVER_INTERRUPT_REQUEST_DECODED {}", fields));
        }
        // A cancellation request must never be gated on writing an Ack to the client.
        // The normal Ack path takes the shared outbound writer before dispatching the
        // request. During heavy streaming, history replay, or client-side backpressure,
        // that writer can be busy long enough that an already-decoded cancel would sit
        // behind outbound bytes instead of signalling the agent's lock-free cancel
        // handle. Queue the Ack through the event channel and signal cancellation first.
        if let Request::Cancel {
            id,
            turn,
            retry,
            close,
        } = request
        {
            let ack_queued = self.client_event_tx.send(ServerEvent::Ack { id }).is_ok();
            // Closing one client's view must not stop what another client runs.
            let shown_elsewhere =
                close.is_some()
                    && self.control.client_connections.read().await.iter().any(
                        |(connection, info)| {
                            *connection != self.client_connection_id
                                && info.session_id == self.client_session_id
                        },
                    );
            let session_id = &self.session_control.session_id;
            let observer = self.control.sessions.turn_observer(session_id);
            let target = observer.as_ref().map(|o| crate::protocol::TurnIdentity {
                runtime_generation: o.runtime_generation().to_owned(),
                turn_id: o.snapshot().0,
            });
            let closing = close.is_some();
            if close
                .as_ref()
                .is_some_and(|id| id != session_id || id != &self.client_session_id)
                || turn
                    .as_ref()
                    .is_some_and(|turn| Some(turn) != target.as_ref())
            {
                if closing {
                    self.send_event(ServerEvent::SessionRetired { id });
                }
                return Ok(ControlFlow::Continue(()));
            }
            if shown_elsewhere && !self.client_is_processing {
                let retired = crate::session::Session::retire_claude_owner(
                    session_id,
                    &self.client_connection_id,
                );
                self.send_event(crate::server::closed_session::response(id, retired));
                return Ok(ControlFlow::Continue(()));
            }
            let _retiring = if !retry {
                match observer
                    .as_ref()
                    .map(|o| o.retire(target.as_ref()))
                    .transpose()
                {
                    Ok(guard) => guard,
                    Err(error) => {
                        self.send_event(crate::server::closed_session::response(id, Err(error)));
                        return Ok(ControlFlow::Continue(()));
                    }
                }
            } else {
                None
            };
            crate::logging::info(&format!(
                "SERVER_INTERRUPT_CANCEL_PRE_ACK_DISPATCH id={} session={} ack_queued={} decoded_to_dispatch_ms={}",
                id,
                self.client_session_id,
                ack_queued,
                request_decoded_at.elapsed().as_millis()
            ));
            let cancel_dispatch_start = Instant::now();
            let close_all = closing && !shown_elsewhere;
            if !close_all {
                recovery_turns::stopped(session_id, retry);
            }
            // Defer this connection's terminal interruption until the
            // boundary is durable. A retry leaves verified input in place.
            let (events, mut deferred) = mpsc::unbounded_channel();
            let persisted = cancel_processing_message(
                &mut ProcessingState {
                    client_is_processing: &mut self.client_is_processing,
                    message_id: &mut self.processing_message_id,
                    session_id: &mut self.processing_session_id,
                    task: &mut self.processing_task,
                },
                &self.session_control,
                &events,
                &self.control.swarm_status(),
                Some(id),
                Some(request_decoded_at),
                Some(self.control.sessions),
            )
            .await;
            if !retry && let Some(observer) = &observer {
                let result = crate::server::closed_session::after_cancel(
                    session_id,
                    &self.agent,
                    observer,
                    self.control.soft_interrupt_queues,
                    close_all,
                    shown_elsewhere.then_some(self.client_connection_id.as_str()),
                )
                .await;
                if let Err(error) = result {
                    self.send_event(crate::server::closed_session::response(id, Err(error)));
                    return Ok(ControlFlow::Continue(()));
                }
            }
            if !persisted {
                let error = anyhow::anyhow!("Could not retire the pending wait");
                self.send_event(crate::server::closed_session::response(id, Err(error)));
                return Ok(ControlFlow::Continue(()));
            }
            while let Ok(event) = deferred.try_recv() {
                if matches!(event, ServerEvent::TurnStopped { .. })
                    && crate::server::state::fanout_session_event(
                        self.control.swarm_members,
                        session_id,
                        event.clone(),
                    )
                    .await
                        > 0
                {
                    continue;
                }
                self.send_event(event);
            }
            if closing {
                self.send_event(ServerEvent::SessionRetired { id });
            }
            crate::logging::info(&format!(
                "SERVER_INTERRUPT_CANCEL_PRE_ACK_DONE id={} session={} dispatch_ms={} total_since_decode_ms={}",
                id,
                self.client_session_id,
                cancel_dispatch_start.elapsed().as_millis(),
                request_decoded_at.elapsed().as_millis()
            ));
            if !self.client_is_processing {
                let mut connections = self.control.client_connections.write().await;
                if let Some(info) = connections.get_mut(&self.client_connection_id) {
                    info.is_processing = false;
                    info.current_tool_name = None;
                }
            }
            if request_lifecycle_logged {
                log_request_lifecycle_handled(
                    self.request_fields("handled", request_id, &request_kind, line.len()),
                    request_lifecycle_start,
                    request_decoded_at,
                );
            }
            return Ok(ControlFlow::Continue(()));
        }

        if matches!(
            &request,
            Request::ScreenContext { .. }
                | Request::ConfigureTools { .. }
                | Request::ListTools { .. }
                | Request::ToolResult { .. }
        ) {
            self.handle_client_control(request).await;
            return Ok(ControlFlow::Continue(()));
        }
        // Queued interrupts receive a receipt only after a successful enqueue.
        if !matches!(request, Request::SoftInterrupt { .. }) {
            let ack = ServerEvent::Ack { id: request.id() };
            let json = encode_event(&ack);
            let ack_start = Instant::now();
            let mut w = self.writer.lock().await;
            if w.write_all(json.as_bytes()).await.is_err() {
                if request_lifecycle_logged {
                    let mut fields = server_request_lifecycle_fields(self.request_fields(
                        "ack_write_failed",
                        request_id,
                        &request_kind,
                        line.len(),
                    ));
                    fields.push((
                        "ack_write_ms".to_string(),
                        ack_start.elapsed().as_millis().to_string(),
                    ));
                    crate::logging::event_warn("SERVER_REQUEST_LIFECYCLE", fields);
                }
                return Ok(ControlFlow::Break(()));
            }
            if request_lifecycle_logged {
                let mut fields = server_request_lifecycle_fields(self.request_fields(
                    "acked",
                    request_id,
                    &request_kind,
                    line.len(),
                ));
                fields.push((
                    "ack_write_ms".to_string(),
                    ack_start.elapsed().as_millis().to_string(),
                ));
                fields.push((
                    "since_decode_ms".to_string(),
                    request_decoded_at.elapsed().as_millis().to_string(),
                ));
                crate::logging::event_info("SERVER_REQUEST_LIFECYCLE", fields);
            }
        }
        // Legacy/direct clients can send a prompt without Subscribe. Their
        // first session action commits ownership, but inspection/attach does not.
        if self.provisional_session
            && matches!(
                &request,
                Request::Message { .. }
                    | Request::SoftInterrupt { .. }
                    | Request::RunSubagent { .. }
            )
        {
            with_client_terminal_env(self.active_terminal_env.clone(), async {
                self.agent.lock().await.activate_concurrency_tracking();
            })
            .await;
            self.provisional_session = false;
        }
        // The initial Subscribe was already resolved before provisional setup.
        if !is_initial_request
            && let Err(message) = resolve_target_subscribe_working_dir(
                &mut request,
                self.control.sessions,
                self.control.swarm_members,
            )
            .await
        {
            self.send_event(ServerEvent::Error {
                id: request.id(),
                message,
                retry_after_secs: None,
                server_resumes: false,
            });
            return Ok(ControlFlow::Continue(()));
        }
        let sdk_session_before_request = self.client_session_id.clone();
        if let Request::Subscribe {
            client_name: Some(name),
            ..
        }
        | Request::ResumeSession {
            client_name: Some(name),
            ..
        } = &request
        {
            self.connection_client_name = Some(name.clone());
        }

        match self.dispatch(request, &mut activity).await? {
            Dispatch::Disconnect => return Ok(ControlFlow::Break(())),
            Dispatch::Next => return Ok(ControlFlow::Continue(())),
            Dispatch::Handled => {}
        }
        if let Some(name) = self.connection_client_name.as_deref() {
            crate::mobile_push::note_client_attached(&self.client_session_id, name);
        }
        if sdk_session_before_request != self.client_session_id {
            drop(tool::sdk::ConnectionGuard(
                self.client_connection_id.clone(),
            ));
            refresh_session(
                self.control.sessions,
                self.control.client_connections,
                &sdk_session_before_request,
            )
            .await;
            refresh_session(
                self.control.sessions,
                self.control.client_connections,
                &self.client_session_id,
            )
            .await;
        }
        if request_lifecycle_logged {
            log_request_lifecycle_handled(
                self.request_fields("handled", request_id, &request_kind, line.len()),
                request_lifecycle_start,
                request_decoded_at,
            );
        }

        Ok(ControlFlow::Continue(()))
    }
}
