//! Purpose: Serve state, history, catalog, rewind and daemon lifecycle requests.
//! Invariants: Preserve direct writer ordering and close on transport failure. Restore the plan after history and drain stranded completions.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_state.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/server/client_checkpoint.rs
//! ├── crates/jcode-app-core/src/server/client_event_control.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_session.rs
//! ├── crates/jcode-app-core/src/server/client_state.rs
//! ├── crates/jcode-app-core/src/server/client_writer.rs
//! ├── crates/jcode-app-core/src/server/live_turn.rs
//! ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
//! └── crates/jcode-app-core/src/server/session_connections.rs
use super::*;

impl Connection<'_> {
    pub(super) async fn dispatch_state(&mut self, request: Request) -> Result<Dispatch> {
        match request {
            Request::ListRewindCheckpoints { id } => {
                checkpoint::list(
                    id,
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                );
            }
            Request::RewindCheckpoint {
                id,
                checkpoint_id,
                mode,
            } => {
                let context = self.restore_context();
                if context.restore(id, &checkpoint_id, mode).await.is_err() {
                    return Ok(Dispatch::Disconnect);
                }
            }
            request @ (Request::Rewind { id, .. } | Request::RewindUndo { id }) => {
                let message_index = match request {
                    Request::Rewind { message_index, .. } => Some(message_index),
                    _ => None,
                };
                let context = self.restore_context();
                if context.restore_legacy(id, message_index).await.is_err() {
                    return Ok(Dispatch::Disconnect);
                }
            }
            Request::Ping { id } => {
                let event = crate::server::session_connections::connection_presence_pong(
                    id,
                    self.control.client_connections,
                    self.control.swarm_members,
                )
                .await;
                let json = encode_event(&event);
                let mut w = self.writer.lock().await;
                if w.write_all(json.as_bytes()).await.is_err() {
                    return Ok(Dispatch::Disconnect);
                }
            }
            Request::PrepareDisconnect { id } => {
                disconnect_response(
                    self.control.sessions,
                    self.control.client_connections,
                    &self.client_connection_id,
                    &self.client_session_id,
                )
                .await;
                drop(tool::sdk::ConnectionGuard(
                    self.client_connection_id.clone(),
                ));
                let json = encode_event(&ServerEvent::Done { id });
                let mut w = self.writer.lock().await;
                if w.write_all(json.as_bytes()).await.is_err() {
                    return Ok(Dispatch::Disconnect);
                }
            }
            Request::GetTodos { .. } => {
                let event =
                    crate::server::client_writer::todos_snapshot_event(&self.client_session_id);
                self.last_pushed_todos = todos_event_key(&event);
                self.send_event(event);
            }
            Request::GetState { id } => {
                if handle_get_state(
                    id,
                    &self.client_session_id,
                    self.client_is_processing,
                    self.session_control.pending_soft_interrupt_count(),
                    self.control.sessions,
                    &self.writer,
                )
                .await
                .is_err()
                {
                    return Ok(Dispatch::Disconnect);
                }
            }
            Request::GetHistory { id } => {
                if handle_get_history(
                    id,
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.provider,
                    self.control.sessions,
                    self.control.client_connections,
                    &self.client_count,
                    &self.writer,
                    &self.server_name,
                    &self.server_icon,
                    None,
                    self.supports_pdf_panels,
                    self.supports_turn_identity,
                    self.recent_history_messages
                        .map(protocol::HistoryBase::recent),
                )
                .await
                .is_err()
                {
                    return Ok(Dispatch::Disconnect);
                }
                // History clears the client's plan graph, so resend the current plan afterward.
                send_swarm_plan_to_session(
                    &self.client_session_id,
                    self.control.swarm_members,
                    self.control.swarm_plans,
                )
                .await;
                if let Some(snapshot) = try_available_models_snapshot(&self.agent).await {
                    self.last_available_models_snapshot = Some(snapshot);
                }
                // A completion that found the agent locked by the history
                // send is queued with no turn left to drain it.
                crate::server::live_turn::run_stranded_background_completions(
                    self.client_session_id.clone(),
                    Arc::clone(&self.agent),
                    crate::server::live_turn::LiveTurnSwarmContext::new(
                        self.control.swarm_members,
                        self.control.swarms_by_id,
                        self.control.event_history,
                        self.control.event_counter,
                        self.control.swarm_event_tx,
                    ),
                )
                .await;
            }
            Request::GetModelCatalog {
                id,
                subscribe_usage_updates,
            } => {
                self.model_usage_updates_enabled = subscribe_usage_updates;
                if handle_get_model_catalog(
                    id,
                    &self.client_session_id,
                    &self.agent,
                    &self.provider,
                    &self.writer,
                )
                .await
                .is_err()
                {
                    return Ok(Dispatch::Disconnect);
                }
                if let Some(snapshot) = try_available_models_snapshot(&self.agent).await {
                    self.last_available_models_snapshot = Some(snapshot);
                }
            }
            Request::GetCompactedHistory {
                id,
                visible_messages,
                recent_history,
            } => {
                if handle_get_compacted_history(
                    id,
                    &self.client_session_id,
                    &self.agent,
                    &self.writer,
                    visible_messages,
                    recent_history,
                )
                .await
                .is_err()
                {
                    return Ok(Dispatch::Disconnect);
                }
            }
            Request::DebugCommand { id, .. } => {
                self.send_event(ServerEvent::Error {
                    id,
                    message: "debug_command is only supported on the debug socket".to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                });
            }
            Request::UpgradeRuntime { id, candidate } => {
                crate::server::runtime_upgrade::handle(
                    id,
                    &candidate,
                    &self.writer,
                    self.control.sessions,
                )
                .await?;
            }
            Request::Reload { id, force } => {
                handle_reload(
                    id,
                    force,
                    &self.client_session_id,
                    &self.agent,
                    self.control.swarm_members,
                    &self.client_event_tx,
                )
                .await;
            }

            _ => unreachable!("only state requests are dispatched here"),
        }
        Ok(Dispatch::Handled)
    }

    fn restore_context(&self) -> checkpoint::RestoreContext<'_> {
        checkpoint::RestoreContext {
            session_id: &self.client_session_id,
            processing: self.client_is_processing,
            agent: &self.agent,
            provider: &self.provider,
            sessions: self.control.sessions,
            connections: self.control.client_connections,
            client_count: &self.client_count,
            writer: &self.writer,
            server_name: &self.server_name,
            server_icon: &self.server_icon,
            pdf_panels: self.supports_pdf_panels,
            turn_identity: self.supports_turn_identity,
            members: self.control.swarm_members,
            plans: self.control.swarm_plans,
            events: &self.client_event_tx,
        }
    }
}
