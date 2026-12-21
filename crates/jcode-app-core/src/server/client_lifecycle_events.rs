//! Purpose: Forward negotiated wire events and multiplex client input with completion, catalog and bus updates.
//! Invariants: Direct reads take priority and retain partial frames. Observe turn metadata before transport projection and preserve event write order.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_events.rs
//! ├── crates/jcode-app-core/src/server/client_event_control.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_turn_execution.rs
//! ├── crates/jcode-app-core/src/server/client_writer.rs
//! ├── crates/jcode-app-core/src/server/connection_metadata.rs
//! ├── crates/jcode-app-core/src/server/model_catalog_retry.rs
//! ├── crates/jcode-app-core/src/server/provider_control.rs
//! ├── crates/jcode-app-core/src/server/session_manager.rs
//! ├── crates/jcode-app-core/src/server/transport_events.rs
//! ├── crates/jcode-base/src/bus.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/transport/mod.rs
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
use super::*;

pub(super) async fn forward_events(
    mut client_event_rx: mpsc::UnboundedReceiver<ServerEvent>,
    writer: Arc<Mutex<crate::transport::WriteHalf>>,
    client_connection_id: String,
    client_connections: Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    sessions: SessionAgents,
    supports_session_accounts: Arc<AtomicBool>,
    supports_turn_identity: bool,
) {
    let mut event_buffer = Vec::new();
    let mut metadata = ConnectionMetadata::default();
    while let Some(event) = client_event_rx.recv().await {
        if matches!(event, ServerEvent::SessionAccountChanged { .. })
            && !supports_session_accounts.load(std::sync::atomic::Ordering::Relaxed)
        {
            continue;
        }
        if ConnectionMetadata::relevant(&event) {
            let mut connections = client_connections.write().await;
            if let Some(info) = connections.get_mut(&client_connection_id)
                && let Some(observer) = sessions.turn_observer(&info.session_id)
                && let Some((processing, tool)) =
                    metadata.observe_attached(&event, observer.runtime_generation())
            {
                info.is_processing = processing;
                info.current_tool_name = tool.map(str::to_owned);
            }
        }
        let Some(event) = event_for_transport(event, supports_turn_identity) else {
            continue;
        };
        encode_event_into(&event, &mut event_buffer);
        let mut w = writer.lock().await;
        if let Err(error) = w.write_all(&event_buffer).await {
            // Disconnects are routine; truncate large swarm events in the log.
            let event_desc = crate::logging::truncate_for_log(&format!("{:?}", event), 200);
            crate::logging::warn(&format!(
                "event_forwarder write failed for connection {} while sending {}: {}",
                client_connection_id, event_desc, error
            ));
            break;
        }
        release_large_event_buffer(&mut event_buffer);
    }
}

impl Connection<'_> {
    pub(super) async fn serve(&mut self, initial_request: Request, mut line: String) -> Result<()> {
        let mut pending_request = Some(initial_request);
        let mut frame = Vec::new();
        loop {
            let is_initial_request = pending_request.is_some();
            let request = if let Some(request) = pending_request.take() {
                request
            } else {
                line.clear();
                tokio::select! {
                    biased;
                    // Prioritize direct client I/O so subscribe/ping/message requests do not get
                    // starved behind noisy background bus traffic.
                    read = read_request_line(&mut self.reader, &mut frame) => {
                        line = match read {
                            Ok(Some(read)) => read,
                            Ok(None) => break, // Client disconnected
                            Err(e) => {
                                crate::logging::error(&format!("Client read error: {}", e));
                                break;
                            }
                        };
                        let mut connections = self.control.client_connections.write().await;
                        if let Some(info) = connections.get_mut(&self.client_connection_id) {
                            info.last_seen = Instant::now();
                        }
                    }
                    done = self.processing_done_rx.recv() => {
                        if let Some(done) = done {
                            reconcile_processing_completions(
                                Some(done), &mut self.processing_done_rx,
                                &mut ProcessingState {
                                    client_is_processing: &mut self.client_is_processing,
                                    message_id: &mut self.processing_message_id,
                                    session_id: &mut self.processing_session_id,
                                    task: &mut self.processing_task,
                                },
                                &self.client_connection_id, self.control.client_connections,
                                &self.control.swarm_status(),
                            ).await;
                        } else {
                            break;
                        }
                        continue;
                    }
                    disconnect_signal = self.disconnect_rx.recv() => {
                        if disconnect_signal.is_some() {
                            crate::logging::info(&format!(
                                "Client connection {} was superseded; disconnecting old owner of session {}",
                                self.client_connection_id, self.client_session_id
                            ));
                            break;
                        }
                        continue;
                    }
                    _ = async {
                        match self.model_catalog_retry.deadline {
                            Some(deadline) => tokio::time::sleep_until(deadline).await,
                            None => std::future::pending::<()>().await,
                        }
                    }, if self.client_subscribed => {
                        let Some(catalog) = try_available_models_catalog_offloaded(&self.agent).await else {
                            self.model_catalog_retry.busy();
                            continue;
                        };
                        self.model_catalog_retry.complete();
                        if !self.last_available_models_snapshot.as_ref().is_some_and(|previous| {
                            Arc::ptr_eq(previous, &catalog.dedup_key)
                                || previous.as_ref() == catalog.dedup_key.as_ref()
                        }) {
                            if let Some(event) = catalog.live_event() {
                                self.send_event(event.clone());
                            } else {
                                crate::logging::warn(&format!(
                                    "Skipping oversized catalog for connection {} ({} bytes)",
                                    self.client_connection_id, catalog.encoded_len
                                ));
                            }
                            self.last_available_models_snapshot = Some(Arc::clone(&catalog.dedup_key));
                        }
                        continue;
                    }
                    // Forward bus events to this client
                    bus_event = self.bus_rx.recv(), if self.client_subscribed => {
                        self.forward_bus_event(bus_event);
                        continue;
                    }
                    // Handle client debug commands from debug socket
                    debug_cmd = self.debug_cmd_rx.recv() => {
                        if let Some((request_id, command)) = debug_cmd
                            && self.client_event_tx
                                .send(ServerEvent::ClientDebugRequest {
                                    id: request_id,
                                    command,
                                })
                                .is_err()
                            && self.client_debug_response_tx.send((
                                request_id,
                                "No TUI client connected".to_string(),
                            )).is_err()
                        {
                            crate::logging::debug("Debug response receiver disconnected");
                        }
                        continue;
                    }
                }
                match decode_request(&line) {
                    Ok(r) => r,
                    Err(e) => {
                        let event = ServerEvent::Error {
                            id: 0,
                            message: format!("Invalid request: {}", e),
                            retry_after_secs: None,
                            server_resumes: false,
                        };
                        let json = encode_event(&event);
                        let mut w = self.writer.lock().await;
                        if w.write_all(json.as_bytes()).await.is_err() {
                            break;
                        }
                        continue;
                    }
                }
            };

            if self
                .handle_request(request, &line, is_initial_request)
                .await?
                .is_break()
            {
                break;
            }
        }
        Ok(())
    }

    fn forward_bus_event(&mut self, bus_event: Result<BusEvent, broadcast::error::RecvError>) {
        match bus_event {
            Ok(BusEvent::ModelUsageUpdated(route)) => {
                if self.model_usage_updates_enabled
                    && self
                        .client_event_tx
                        .send(ServerEvent::ModelUsageUpdated { route: *route })
                        .is_err()
                {
                    crate::logging::debug("Client disconnected before model usage update");
                }
            }
            Ok(BusEvent::ModelsUpdated) => {
                // One pending refresh per connection. Repeated events must
                // not reset the busy backoff or allocate waiting tasks.
                self.model_catalog_retry.queue();
            }
            Ok(BusEvent::CredentialsChanged {
                provider,
                account_label,
            }) => {
                self.send_event(ServerEvent::CredentialsChanged {
                    provider,
                    account_label,
                });
            }
            // Push the todo card to windows showing this session, so
            // they do not each poll for it. One todo-tool call writes
            // todos, goals and plan in turn; identical snapshots are
            // not resent.
            Ok(BusEvent::TodoStateStored(session_id)) => {
                if session_id == self.client_session_id {
                    let event =
                        crate::server::client_writer::todos_snapshot_event(&self.client_session_id);
                    let key = todos_event_key(&event);
                    if key != self.last_pushed_todos {
                        self.last_pushed_todos = key;
                        self.send_event(event);
                    }
                }
            }
            // Missed bus events may include a todo write. The client no
            // longer polls, so resend the snapshot rather than guess.
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                // A catalog update may also have been lost.
                self.model_catalog_retry.queue();
                let event =
                    crate::server::client_writer::todos_snapshot_event(&self.client_session_id);
                let key = todos_event_key(&event);
                if key != self.last_pushed_todos {
                    self.last_pushed_todos = key;
                    self.send_event(event);
                }
            }
            Ok(BusEvent::BatchProgress(progress)) => {
                if progress.session_id == self.client_session_id {
                    self.send_event(ServerEvent::BatchProgress { progress });
                }
            }
            Ok(BusEvent::SidePanelUpdated(update)) => {
                if update.session_id == self.client_session_id {
                    self.send_event(ServerEvent::SidePanelState {
                        snapshot: crate::server::client_writer::side_panel_for_client(
                            update.snapshot,
                            self.supports_pdf_panels,
                        ),
                    });
                }
            }
            Ok(BusEvent::AppletsUpdated(update)) => {
                if update.session_id == self.client_session_id {
                    self.send_event(ServerEvent::AppletState {
                        session_id: update.session_id,
                        snapshot: update.snapshot,
                    });
                }
            }
            Ok(BusEvent::CompactionFinished) => {
                let target = Arc::clone(&self.agent);
                let tx = self.client_event_tx.clone();
                tokio::spawn(async move {
                    if let Some(event) = poll_agent_compaction_completion(target).await
                        && tx.send(event).is_err()
                    {
                        crate::logging::debug("Client disconnected before compaction update");
                    }
                });
            }
            _ => {}
        }
    }
}
