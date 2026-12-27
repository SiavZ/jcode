//! Purpose: Forward daemon events to the client during prompts and between them.
//! Invariants: Only one reader holds the daemon socket; a reserved session reads its own replies.
//! Outbound module/file tree:
//! src/cli/acp/daemon_events.rs
//! ├── src/cli/acp.rs
//! ├── src/cli/acp/client_requests.rs
//! ├── src/cli/acp/event_mapper.rs
//! ├── src/cli/acp/wake_relay.rs
//! ├── external: serde_json [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/daemon_events.rs
//! ├── src/cli/acp/prompt_execution.rs
//! ├── src/cli/acp/session_catalog.rs
//! └── src/cli/acp/session_endpoints.rs
use super::*;

/// How often an idle reader checks that its session is still the attached one.
const IDLE_RECHECK: std::time::Duration = std::time::Duration::from_secs(2);
/// A restarting daemon is usually back within seconds; give it about two minutes.
const REATTACH_ATTEMPTS: usize = 60;
const REATTACH_BACKOFF: std::time::Duration = std::time::Duration::from_secs(2);

/// EOF or a reset socket from the daemon, as opposed to a client-side write failure.
pub(super) fn daemon_connection_lost(error: &anyhow::Error) -> bool {
    let text = format!("{error:#}");
    text.contains("Jcode daemon disconnected")
        || error.chain().any(|cause| {
            cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
                matches!(
                    io.kind(),
                    std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::UnexpectedEof
                )
            })
        })
}

impl AcpRuntime {
    /// Send one daemon event to the client as ACP session updates.
    pub(super) async fn forward_daemon_event(
        &self,
        session: &Arc<DaemonSession>,
        mapper: &mut EventMapper,
        event: ServerEvent,
    ) -> Result<()> {
        let applied = session.ui_state.lock().await.apply_model_event(&event);
        self.forward_applied_event(session, mapper, event, applied)
            .await
    }

    /// `applied`: the event changed the model state the client is shown.
    async fn forward_applied_event(
        &self,
        session: &Arc<DaemonSession>,
        mapper: &mut EventMapper,
        event: ServerEvent,
        applied: bool,
    ) -> Result<()> {
        let id = &session.session_id;
        session.observe_own_turn_end(&event);
        // `_jcode/*` notes ride the same path, so they also flow between turns.
        let notes = session.ext.observe(id, &event);
        let suppress_notification_fallback = matches!(&event, ServerEvent::Notification { .. })
            && !self.client.capabilities().notices
            && notes
                .iter()
                .any(|(extension, _, _)| self.ext_enabled(extension));
        self.write_ext_notes(notes).await?;
        self.report_injected_steers(session, &event).await?;
        match event {
            ServerEvent::TokenUsage {
                input,
                cache_read_input,
                cache_creation_input,
                prompt_tokens,
                effective_budget,
                ..
            } => {
                let (provider, limit) = {
                    let state = session.ui_state.lock().await;
                    (
                        state.provider_name.clone().unwrap_or_else(String::new),
                        effective_budget
                            .filter(|n| *n > 0)
                            .map_or_else(|| state.context_limit(), |n| n as u64),
                    )
                };
                // The daemon's resolved prompt size wins over one derived from counters.
                let used = prompt_tokens.unwrap_or_else(|| {
                    crate::compaction::effective_context_tokens_from_usage(
                        &provider,
                        input,
                        cache_read_input,
                        cache_creation_input,
                    )
                });
                self.write_notification("session/update",json!({"sessionId":id,"update":{"sessionUpdate":"usage_update","used":used,"size":limit}})).await
            }
            event @ (ServerEvent::ModelChanged { .. }
            | ServerEvent::ReasoningEffortChanged { .. }
            | ServerEvent::SessionAccountChanged { .. }
            | ServerEvent::AvailableModelsUpdated { .. }) => {
                // The daemon strips routes from catalogs too large to broadcast, so fetch them.
                let slim = matches!(&event, ServerEvent::AvailableModelsUpdated {
                    available_models,
                    available_model_routes,
                    ..
                } if available_model_routes.is_empty() && !available_models.is_empty());
                if applied {
                    self.write_config_option_update(session).await?;
                }
                if slim {
                    session.fetch_model_catalog().await;
                }
                Ok(())
            }
            ServerEvent::History {
                id: reply,
                available_models,
                available_model_routes,
                ..
            } if session.take_catalog_fetch(reply) => {
                // Only the catalog: a model switch made since the fetch must stand.
                {
                    let mut state = session.ui_state.lock().await;
                    state.available_models = available_models;
                    state.available_model_routes = available_model_routes;
                }
                self.write_config_option_update(session).await
            }
            ServerEvent::Error {
                id: reply, message, ..
            } if session.take_catalog_fetch(reply) => {
                crate::logging::warn(&format!("ACP model catalog refresh failed: {message}"));
                Ok(())
            }
            ServerEvent::AskUser {
                request_id,
                questions,
                ..
            } => {
                self.answer_ask_user(Arc::clone(session), request_id, questions);
                Ok(())
            }
            ServerEvent::ToolApproval {
                request_id,
                tool_call_id,
                tool_name,
                input,
            } => {
                self.answer_tool_approval(
                    Arc::clone(session),
                    request_id,
                    tool_call_id,
                    tool_name,
                    input,
                );
                Ok(())
            }
            ServerEvent::FullAccessCheck { request_id } => {
                self.answer_full_access_check(Arc::clone(session), request_id);
                Ok(())
            }
            event => {
                if matches!(event, ServerEvent::Compaction { .. }) {
                    let compaction = self.client.finish_compaction(id);
                    self.write_compaction_update(id, &compaction, "completed")
                        .await?;
                }
                for RoutedUpdate { session_id, update } in mapper.map_event_routed(event) {
                    if suppress_notification_fallback {
                        continue;
                    }
                    self.write_notification(
                        "session/update",
                        json!({"sessionId":session_id.as_deref().unwrap_or(id),"update":update}),
                    )
                    .await?;
                }
                Ok(())
            }
        }
    }

    pub(super) async fn write_compaction_update(
        &self,
        session_id: &str,
        compaction_id: &str,
        status: &str,
    ) -> Result<()> {
        if !self.client.takes_compaction_updates() {
            return Ok(());
        }
        self.write_notification("session/update",json!({"sessionId":session_id,"update":{"sessionUpdate":"compaction_update","compactionId":compaction_id,"status":status}})).await
    }

    /// Start jcode's summary compaction. It finishes in the background; the
    /// `Compaction` event that applies it reports `completed` under the same id.
    pub(super) async fn start_compaction(
        &self,
        session: &DaemonSession,
        focus: Option<String>,
    ) -> Result<String> {
        let id = session.next_id();
        session.send(&Request::Compact { id, focus }).await?;
        let reply = control::wait(
            session,
            id,
            |event| matches!(event, ServerEvent::CompactResult { id: reply, .. } if *reply == id),
        )
        .await?;
        let ServerEvent::CompactResult {
            message, success, ..
        } = reply
        else {
            unreachable!("control::wait only accepts the compact result")
        };
        if success {
            let compaction = self.client.begin_compaction(&session.session_id);
            self.write_compaction_update(&session.session_id, &compaction, "in_progress")
                .await?;
        }
        Ok(message)
    }

    /// Read the daemon while no prompt or control owns the session, so events
    /// between turns (a background task finishing) reach the client as they
    /// happen instead of inside the next prompt's reply.
    pub(super) fn spawn_idle_events(&self, session: Arc<DaemonSession>) {
        let runtime = self.clone();
        tokio::spawn(async move {
            if let Err(error) = runtime.read_idle_events(Arc::clone(&session)).await {
                crate::logging::warn(&format!("ACP idle event reader stopped: {error:#}"));
                if daemon_connection_lost(&error)
                    && let Some(session) = runtime.reattach_after_daemon_loss(&session, false).await
                {
                    runtime.spawn_idle_events(session);
                } else if runtime.is_attached(&session).await
                    && let Err(error) = runtime.end_reported_turn(&session).await
                {
                    crate::logging::warn(&format!("ACP turn state not written: {error:#}"));
                }
            }
        });
    }

    /// The daemon restarted or crashed under this session. Attach it to the next
    /// daemon, so the client's later requests do not fail on a dead socket
    /// (T3 Code otherwise shows them as a sign-in error). `prompt` hands the
    /// new session to the running prompt, which reads it until the prompt ends.
    /// `None` when the daemon stayed away or the client closed, replaced or
    /// cancelled the session meanwhile.
    pub(super) async fn reattach_after_daemon_loss(
        &self,
        old: &Arc<DaemonSession>,
        prompt: bool,
    ) -> Option<Arc<DaemonSession>> {
        let cwd = old.working_dir.clone()?;
        for _ in 0..REATTACH_ATTEMPTS {
            if !self.is_attached(old).await || old.cancel_requested.load(Ordering::SeqCst) {
                return None;
            }
            match self
                .attach_existing_session(
                    old.session_id.clone(),
                    cwd.clone(),
                    false,
                    old.mcp_servers.clone(),
                )
                .await
            {
                Ok(mut session) => {
                    session.activity = Arc::clone(&old.activity);
                    session.ext = old.ext.reattached();
                    // Mid-prompt the new connection keeps answering for it.
                    let planning = permission::set_tool_approval(
                        &session,
                        prompt || self.routes_idle_approvals(),
                    )
                    .await;
                    let queued = {
                        let state = session.ui_state.get_mut();
                        state.planning_mode = planning;
                        state.inherit_route(&*old.ui_state.lock().await)
                    };
                    *session
                        .always_allowed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = old
                        .always_allowed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    session.prompt_running.store(prompt, Ordering::SeqCst);
                    // Replies to the old connection's ids may still be replayed here.
                    session.next_request_id.fetch_max(
                        old.next_request_id.load(Ordering::Relaxed),
                        Ordering::Relaxed,
                    );
                    // Before the client can reach this session and choose again.
                    if let Some(value) = queued
                        && self.is_attached(old).await
                    {
                        let id = session.next_id();
                        if let Err(error) = set_session_model(&session, id, &value, true).await {
                            crate::logging::warn(&format!(
                                "ACP model change queued before the daemon went away was not applied: {error:#}"
                            ));
                        }
                        // The client was shown the change as made; tell it what holds now.
                        if let Err(error) = self.write_config_option_update(&session).await {
                            crate::logging::warn(&format!("ACP model update not sent: {error:#}"));
                        }
                    }
                    let session = Arc::new(session);
                    {
                        let mut sessions = self.sessions.lock().await;
                        let current = sessions.get(&old.session_id);
                        if !current.is_some_and(|current| Arc::ptr_eq(current, old)) {
                            let closed = current.is_none();
                            drop(sessions);
                            // The daemon took this connection for another client
                            // and let the session live on when it was closed.
                            if closed {
                                let id = session.next_id();
                                let close = session_close::close_request(id, &old.session_id);
                                if let Err(error) = session.send(&close).await {
                                    crate::logging::warn(&format!(
                                        "ACP close was not delivered: {error:#}"
                                    ));
                                }
                            }
                            return None;
                        }
                        sessions.insert(session.session_id.clone(), Arc::clone(&session));
                    }
                    crate::logging::info(&format!(
                        "ACP session {} reattached after the daemon went away",
                        session.session_id
                    ));
                    return Some(session);
                }
                Err(error) => {
                    crate::logging::warn(&format!(
                        "ACP session {} reattach failed, retrying: {error:#}",
                        old.session_id
                    ));
                    tokio::time::sleep(REATTACH_BACKOFF).await;
                }
            }
        }
        None
    }

    pub(super) async fn is_attached(&self, session: &Arc<DaemonSession>) -> bool {
        self.sessions
            .lock()
            .await
            .get(&session.session_id)
            .is_some_and(|current| Arc::ptr_eq(current, session))
    }

    async fn read_idle_events(&self, session: Arc<DaemonSession>) -> Result<()> {
        let mut mapper = EventMapper::new(session.session_id.clone(), self.profile)
            .with_client_capabilities(self.client.capabilities())
            .with_activity(Arc::clone(&session.activity))
            .with_mcp_servers(&session.mcp_servers);
        loop {
            // Enabled before the checks below, so a handoff between them still wakes us.
            let handoff = session.reader_handoff.notified();
            tokio::pin!(handoff);
            handoff.as_mut().enable();
            if !self.is_attached(&session).await {
                return Ok(());
            }
            if session.prompt_running.load(Ordering::SeqCst) {
                tokio::select! {
                    _ = &mut handoff => {}
                    _ = tokio::time::sleep(IDLE_RECHECK) => {}
                }
                continue;
            }
            let reading = session.idle_reader.lock().await;
            if session.prompt_running.load(Ordering::SeqCst) {
                continue;
            }
            // Dropping a pending read is safe: a partial frame stays in `wire_frame`.
            let event = tokio::select! {
                biased;
                _ = &mut handoff => continue,
                _ = tokio::time::sleep(IDLE_RECHECK) => continue,
                event = session.read_event() => event?,
            };
            if turn_signal::is_signal(&event) {
                if !self.is_attached(&session).await {
                    return Ok(());
                }
                if !self.hold_turn_signal(&session, &event) {
                    self.write_turn_signal(&session, &event).await?;
                }
                continue;
            }
            let Some(event) = self.hold_for_wake(&session, event).await else {
                continue;
            };
            // Before a control may read: its reply is newer than this event, which
            // a client that does not read its output can hold up below.
            let applied = session.ui_state.lock().await.apply_model_event(&event);
            drop(reading);
            if !self.is_attached(&session).await {
                return Ok(());
            }
            if self.profile.is_extended() {
                self.write_jcode_extension_event(&session.session_id, &event)
                    .await?;
            }
            self.forward_applied_event(&session, &mut mapper, event, applied)
                .await?;
        }
    }
}
