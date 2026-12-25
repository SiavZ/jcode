//! Purpose: Handle ACP session admission, attachment and cancellation endpoints.
//! Invariants: One prompt owns session admission until its response finishes.
//! Outbound module/file tree:
//! src/cli/acp/session_endpoints.rs
//! ├── src/cli/acp.rs
//! ├── src/cli/acp/control.rs
//! ├── external: serde_json [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/session_endpoints.rs
//! └── src/cli/acp.rs
use super::session_wire::not_sent;
use super::*;

/// Each waits up to the control timeout for the wire.
const CLOSE_RETRIES: usize = 3;

impl AcpRuntime {
    pub(super) async fn handle_session_new(&self, message: JsonRpcMessage) -> Result<()> {
        let Some(id) = message.id else {
            return Ok(());
        };
        let cwd = match cwd_from_params(&message.params) {
            Ok(cwd) => cwd,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        let mcp_servers = match acp_mcp_servers(&message.params) {
            Ok(servers) => servers,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        match self.create_new_session(cwd, mcp_servers).await {
            Ok(session) => {
                let session_id = session.session_id.clone();
                let planning =
                    permission::set_tool_approval(&session, self.routes_idle_approvals()).await;
                session.ui_state.lock().await.planning_mode = planning;
                let state = session.ui_state.lock().await.clone();
                let session = Arc::new(session);
                self.sessions
                    .lock()
                    .await
                    .insert(session_id.clone(), Arc::clone(&session));
                let mut result = json!({"sessionId":session_id});
                insert_session_configuration(&mut result, &state);
                session.note_config_options(&session_config_options(&state));
                self.write_result(id, result).await?;
                self.write_available_commands(&session_id).await?;
                self.spawn_idle_events(session);
            }
            Err(error) => {
                self.write_error_value(
                    id,
                    JSONRPC_INTERNAL_ERROR,
                    format!("Failed to create Jcode session: {error:#}"),
                )
                .await?
            }
        }
        Ok(())
    }

    pub(super) async fn handle_session_load(
        &self,
        message: JsonRpcMessage,
        replay_history: bool,
    ) -> Result<()> {
        let Some(id) = message.id else {
            return Ok(());
        };
        let session_id = match required_session_id(&message.params) {
            Ok(value) => value,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        // A swarm worker is never attached; see replay_swarm_worker.
        if self.is_reported_worker(&session_id).await {
            return self
                .replay_swarm_worker(id, session_id, replay_history)
                .await;
        }
        let cwd = match cwd_from_params(&message.params) {
            Ok(value) => value,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        let mcp_servers = match acp_mcp_servers(&message.params) {
            Ok(servers) => servers,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        match self
            .attach_existing_session(session_id.clone(), cwd, replay_history, mcp_servers)
            .await
        {
            Ok(session) => {
                let planning =
                    permission::set_tool_approval(&session, self.routes_idle_approvals()).await;
                session.ui_state.lock().await.planning_mode = planning;
                let state = session.ui_state.lock().await.clone();
                let session = Arc::new(session);
                self.sessions
                    .lock()
                    .await
                    .insert(session.session_id.clone(), Arc::clone(&session));
                let mut result = json!({});
                insert_session_configuration(&mut result, &state);
                session.note_config_options(&session_config_options(&state));
                self.write_result(id, result).await?;
                self.write_available_commands(&session_id).await?;
                self.restate_open_turn(&session).await?;
                self.spawn_idle_events(session);
            }
            Err(error) => {
                self.write_error_value(
                    id,
                    JSONRPC_INTERNAL_ERROR,
                    format!("Failed to attach Jcode session '{session_id}': {error:#}"),
                )
                .await?
            }
        }
        Ok(())
    }

    pub(super) async fn handle_session_prompt(&self, message: JsonRpcMessage) -> Result<()> {
        let Some(id) = message.id else {
            return Ok(());
        };
        let session_id = match required_session_id(&message.params) {
            Ok(value) => value,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        let explicit_skill = explicit_skill_from_params(&message.params);
        let (text, images) = match prompt_from_params(&message.params) {
            Ok(value) => value,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        let session = self.sessions.lock().await.get(&session_id).cloned();
        let Some(session) = session else {
            self.write_error_value(
                id,
                JSONRPC_INVALID_PARAMS,
                format!("Unknown ACP session id: {session_id}"),
            )
            .await?;
            return Ok(());
        };
        if session
            .prompt_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            self.write_error_value(
                id,
                JSONRPC_SERVER_ERROR,
                format!("Session {session_id} is already processing a prompt"),
            )
            .await?;
            return Ok(());
        }
        session.cancel_requested.store(false, Ordering::SeqCst);
        let guard = control::PromptGuard(Arc::clone(&session));
        let runtime = self.clone();
        tokio::spawn(async move {
            let mut guard = guard;
            let full_access = runtime.wake_poster.is_some()
                && matches!(
                    session.ui_state.lock().await.provider_name.as_deref(),
                    Some("Claude Code" | "claude-code")
                )
                && wake_relay::t3_full_access().await;
            permission::route_approvals_for_prompt(&session, true, Some(full_access)).await;
            let result = runtime
                .run_prompt_inner(
                    id.clone(),
                    Arc::clone(&session),
                    text,
                    images,
                    explicit_skill,
                    &mut guard,
                )
                .await;
            // The guard follows a reattached session through daemon restarts.
            runtime.flush_turn_signals(&guard.0).await;
            permission::route_approvals_for_prompt(&guard.0, runtime.routes_idle_approvals(), None)
                .await;
            drop(guard);
            let output = match result {
                Ok(response) => runtime.write_value(response).await,
                Err(error) => {
                    runtime
                        .write_error_value(
                            id,
                            JSONRPC_INTERNAL_ERROR,
                            format!("Prompt failed: {error:#}"),
                        )
                        .await
                }
            };
            if let Err(error) = output {
                crate::logging::warn(&format!("Failed to report ACP prompt error: {error:#}"));
            }
        });
        Ok(())
    }

    /// `session/set_mode`: `plan` turns on the daemon's planning mode.
    pub(super) async fn handle_set_mode(&self, message: JsonRpcMessage) -> Result<()> {
        let Some(id) = message.id else {
            return Ok(());
        };
        let session_id = match required_session_id(&message.params) {
            Ok(value) => value,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        let planning = match message.params.get("modeId").and_then(Value::as_str) {
            Some(MODE_DEFAULT) => false,
            Some(MODE_PLAN) => true,
            other => {
                let text =
                    format!("Unknown session mode {other:?}; use {MODE_DEFAULT} or {MODE_PLAN}");
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, text)
                    .await?;
                return Ok(());
            }
        };
        let session = self.sessions.lock().await.get(&session_id).cloned();
        let Some(session) = session else {
            self.write_error_value(
                id,
                JSONRPC_INVALID_PARAMS,
                format!("Unknown ACP session id: {session_id}"),
            )
            .await?;
            return Ok(());
        };
        if session
            .prompt_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            self.write_error_value(
                id,
                JSONRPC_SERVER_ERROR,
                format!("Session {session_id} is processing a prompt; retry when it finishes"),
            )
            .await?;
            return Ok(());
        }
        let _guard = control::PromptGuard(Arc::clone(&session));
        let request_id = session.next_id();
        let result = match session
            .send(&Request::SetPlanningMode {
                id: request_id,
                enabled: planning,
            })
            .await
        {
            Ok(()) => wait_for_done(&session, request_id).await,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            drop(_guard);
            self.write_error_value(
                id,
                JSONRPC_SERVER_ERROR,
                format!("Failed to set session mode: {error:#}"),
            )
            .await?;
            return Ok(());
        }
        session.ui_state.lock().await.planning_mode = planning;
        let mode = if planning { MODE_PLAN } else { MODE_DEFAULT };
        self.write_notification(
            "session/update",
            json!({"sessionId":session_id,"update":{"sessionUpdate":"current_mode_update","currentModeId":mode}}),
        )
        .await?;
        drop(_guard);
        self.write_result(id, json!({})).await
    }

    pub(super) async fn handle_session_cancel(&self, message: JsonRpcMessage) -> Result<()> {
        let session_id = match required_session_id(&message.params) {
            Ok(value) => value,
            Err(error) => {
                if let Some(id) = message.id {
                    self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                        .await?;
                }
                return Ok(());
            }
        };
        let session = self.sessions.lock().await.get(&session_id).cloned();
        if let Some(session) = &session
            && !session.prompt_running.load(Ordering::SeqCst)
            && let Some(turn) = session.daemon_open_turn()
        {
            // No prompt drives this turn, so `cancel_requested` stays clear:
            // it would refuse the next prompt's requests.
            let open = turn.clone();
            cancel_daemon_turn(session, Some(turn), move |session| {
                session.open_turn().as_ref() == Some(&open)
            })
            .await;
        } else if let Some(session) = session
            && session.prompt_running.load(Ordering::SeqCst)
        {
            session.cancel_requested.store(true, Ordering::SeqCst);
            session.cancel_notify.notify_waiters();
            // A queued prompt has not reached the daemon; its own turn runs on.
            if !session.prompt_queued.load(Ordering::SeqCst) {
                // The next prompt clears the flag; its turn must not be cancelled.
                cancel_daemon_turn(&session, None, |session| {
                    session.cancel_requested.load(Ordering::SeqCst)
                })
                .await;
            }
        }
        // After cancel_requested is set: requests registered later see it.
        self.client.cancel_session(&session_id);
        if let Some(id) = message.id {
            self.write_result(id, json!({})).await?;
        }
        Ok(())
    }

    pub(super) async fn handle_session_close(&self, message: JsonRpcMessage) -> Result<()> {
        let Some(id) = message.id else {
            return Ok(());
        };
        let session_id = match required_session_id(&message.params) {
            Ok(value) => value,
            Err(error) => {
                self.write_error_value(id, JSONRPC_INVALID_PARAMS, error)
                    .await?;
                return Ok(());
            }
        };
        if let Some(session) = self.sessions.lock().await.remove(&session_id) {
            session.cancel_requested.store(true, Ordering::SeqCst);
            session.cancel_notify.notify_waiters();
            let cancel = Request::Cancel {
                id: session.next_id(),
                turn: None,
                close: Some(session_id.clone()),
                retry: false,
            };
            if let Err(error) = session.send(&cancel).await {
                self.client.cancel_session(&session_id);
                // Beside the dispatcher: the other sessions must not wait.
                let runtime = self.clone();
                tokio::spawn(async move {
                    if let Err(error) = runtime
                        .finish_close(id, session_id, session, cancel, error)
                        .await
                    {
                        crate::logging::warn(&format!("ACP close was not answered: {error:#}"));
                    }
                });
                return Ok(());
            }
        } else {
            // Not attached from here, but the daemon may still run it, for
            // another client or for none.
            let request = Request::Cancel {
                id: 1,
                turn: None,
                retry: false,
                close: Some(session_id.clone()),
            };
            let asked = jcode_ext::one_shot_request(&request, |event| match event {
                ServerEvent::Done { .. } => Some(Ok(())),
                ServerEvent::Error { message, .. } => Some(Err(anyhow::anyhow!(message))),
                _ => None,
            });
            if let Err(error) = asked.await {
                crate::logging::debug(&format!("No daemon to close {session_id}: {error:#}"));
                // A kept wait would send the closed session's request again.
                crate::server::cancel_pending_resume(&session_id);
            }
        }
        self.client.cancel_session(&session_id);
        self.write_result(id, json!({})).await?;
        Ok(())
    }

    /// Deliver a close's cancel the busy wire refused. If that fails the turn
    /// still runs: say so, and keep the session so that it can be closed again.
    async fn finish_close(
        &self,
        id: Value,
        session_id: String,
        session: Arc<DaemonSession>,
        cancel: Request,
        error: anyhow::Error,
    ) -> Result<()> {
        let mut result = Err(error);
        for _ in 0..CLOSE_RETRIES {
            // Opened again: this cancel could hit the new prompt.
            if !matches!(&result, Err(error) if not_sent(error))
                || self.sessions.lock().await.contains_key(&session_id)
            {
                break;
            }
            result = session.send(&cancel).await;
        }
        let Err(error) = result else {
            return self.write_result(id, json!({})).await;
        };
        crate::logging::warn(&format!(
            "ACP close did not stop the turn of session {session_id}: {error:#}"
        ));
        let mut sessions = self.sessions.lock().await;
        sessions.entry(session_id).or_insert(session);
        drop(sessions);
        self.write_error_value(
            id,
            JSONRPC_SERVER_ERROR,
            format!("Failed to stop the session's turn: {error:#}"),
        )
        .await
    }
}

/// Send a `Cancel`; one the busy wire refused is sent again beside the
/// dispatcher for as long as `wanted` holds.
async fn cancel_daemon_turn(
    session: &Arc<DaemonSession>,
    turn: Option<crate::protocol::TurnIdentity>,
    wanted: impl Fn(&DaemonSession) -> bool + Send + Sync + 'static,
) {
    let id = session.next_id();
    let cancel = Request::Cancel {
        id,
        turn,
        retry: false,
        close: None,
    };
    let Err(error) = session.send(&cancel).await else {
        return;
    };
    crate::logging::warn(&format!(
        "ACP cancel was not delivered to the daemon: {error:#}"
    ));
    if not_sent(&error) {
        let session = Arc::clone(session);
        tokio::spawn(async move {
            if wanted(&session)
                && let Err(error) = session.send_while(&cancel, || wanted(&session)).await
            {
                crate::logging::warn(&format!("ACP cancel was given up: {error:#}"));
            }
        });
    }
}
