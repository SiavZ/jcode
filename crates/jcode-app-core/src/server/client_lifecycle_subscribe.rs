//! Purpose: Validate creation options and negotiate an attachment to a provisional or existing session.
//! Invariants: Resolve the target before committing the attachment. Reject mismatches and apply account pins and capabilities only to the intended session.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
//! ├── crates/jcode-app-core/src/server/account_startup.rs
//! ├── crates/jcode-app-core/src/server/client_event_control.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_session.rs
//! ├── crates/jcode-app-core/src/server/client_subscribe_context.rs
//! ├── crates/jcode-app-core/src/server/provider_control.rs
//! ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
//! ├── crates/jcode-app-core/src/session_env.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/session.rs
//! └── external: std [runtime]
use super::*;

impl Connection<'_> {
    pub(super) async fn dispatch_subscribe(&mut self, request: Request) -> Result<Dispatch> {
        let Request::Subscribe {
            id,
            agent_profile_name,
            system_prompt,
            tool_allowlist,
            supports_pdf_panels: requested_pdf_panels,
            supports_user_response: requested_user_response,
            supports_ask_user: requested_ask_user,
            supports_server_failover: requested_server_failover,
            supports_turn_identity: _,
            routes_tool_approvals,
            working_dir: subscribe_working_dir,
            selfdev,
            target_session_id,
            require_live,
            client_instance_id,
            client_has_local_history,
            history_base,
            allow_session_takeover,
            crash_on_disconnect: _,
            continue_on_disconnect: requested_continuation,
            terminal_env,
            account_pins: requested_account_pins,
            supports_session_accounts: requested_session_accounts,
            client_name: _,
            mcp_servers,
        } = request
        else {
            unreachable!("only Subscribe is dispatched here")
        };
        let working_dir = match validated_subscribe_working_dir(
            subscribe_working_dir.as_deref(),
            requested_continuation,
        ) {
            Ok(dir) => dir,
            Err(message) => {
                self.send_event(ServerEvent::Error {
                    id,
                    message,
                    retry_after_secs: None,
                    server_resumes: false,
                });
                return Ok(Dispatch::Next);
            }
        };
        let profile = match new_session_agent_profile(
            self.provisional_session,
            target_session_id.as_deref(),
            agent_profile_name.as_deref(),
            working_dir,
        ) {
            Ok(profile) => profile,
            Err(error) => {
                self.send_event(ServerEvent::Error {
                    id,
                    message: format!("{error:#}"),
                    retry_after_secs: None,
                    server_resumes: false,
                });
                return Ok(Dispatch::Next);
            }
        };
        if let Some(profile) = profile
            && let Err(error) = self.agent.lock().await.set_agent_profile(Some(profile))
        {
            self.send_event(ServerEvent::Error {
                id,
                message: format!("Failed to save agent profile: {error:#}"),
                retry_after_secs: None,
                server_resumes: false,
            });
            return Ok(Dispatch::Next);
        }
        if let Err(error) = apply_creation_overrides(
            &self.agent,
            self.provisional_session,
            target_session_id.as_deref(),
            tool_allowlist,
            system_prompt.as_deref(),
        )
        .await
        {
            if let Err(send_error) = self.client_event_tx.send(ServerEvent::Error {
                id,
                message: error.to_string(),
                retry_after_secs: None,
                server_resumes: false,
            }) {
                crate::logging::debug(&format!(
                    "Client disconnected before creation policy rejection: {send_error}"
                ));
            }
            return Ok(Dispatch::Disconnect);
        }
        // Empty Subscribe snapshots clear terminal variables inherited from a prior pane.
        self.continue_on_disconnect = requested_continuation;
        self.supports_pdf_panels = requested_pdf_panels;
        self.supports_session_accounts.store(
            requested_session_accounts,
            std::sync::atomic::Ordering::Relaxed,
        );
        self.recent_history_messages = history_base.and_then(|base| base.recent_messages);
        self.supports_ask_user
            .store(requested_ask_user, std::sync::atomic::Ordering::Relaxed);
        self.supports_server_failover = requested_server_failover;
        self.active_terminal_env = terminal_env;
        // Register MCP servers before either attachment path constructs its manager.
        let mcp_session_id = match target_session_id.as_deref() {
            Some(target)
                if crate::session::session_exists(target)
                    || self.control.sessions.read().await.contains_key(target) =>
            {
                target.to_string()
            }
            _ => self.client_session_id.clone(),
        };
        crate::session_env::set_session_mcp_servers(&mcp_session_id, mcp_servers);
        self.current_client_instance_id = client_instance_id.clone();
        {
            let mut connections = self.control.client_connections.write().await;
            if let Some(info) = connections.get_mut(&self.client_connection_id) {
                info.client_instance_id = client_instance_id.clone();
                info.supports_user_response = requested_user_response;
                info.ask_user_tx = requested_ask_user.then(|| self.stdin_req_tx.clone());
                info.terminal_env = self.active_terminal_env.clone();
            }
        }
        if let Some(target_session_id) = target_session_id {
            // A brand-new desktop panel has no transcript on disk until
            // its first prompt. Its creator connection can detach before
            // the panel connection arrives, while the live agent is
            // already registered in memory. Treat that as an existing
            // session or the target-aware subscribe silently creates a
            // different session and every subsequent command reports a
            // wrong-session attachment.
            if require_live
                || crate::session::session_exists(&target_session_id)
                || self
                    .control
                    .sessions
                    .read()
                    .await
                    .contains_key(&target_session_id)
            {
                let pre_resume_session_id = self.client_session_id.clone();
                let queued = session::queued_before_attach(&target_session_id);
                // The attach publishes the session and runs its queued wakes
                // before this client can send `SetToolApproval`. A bridge from
                // before `routes_tool_approvals` may route too: wait for its word.
                let older_bridge =
                    !routes_tool_approvals && client_instance_id.as_deref() == Some("acp");
                if (routes_tool_approvals || older_bridge) && self.tool_approval_session.is_none() {
                    tool::client_approval::route_during_setup(
                        &target_session_id,
                        self.stdin_req_tx.clone(),
                        older_bridge,
                    );
                    self.tool_approval_session = Some(target_session_id.clone());
                }
                self.agent = with_client_terminal_env(
                    self.active_terminal_env.clone(),
                    handle_resume_session(
                        id,
                        target_session_id.clone(),
                        require_live,
                        subscribe_working_dir.as_deref(),
                        client_instance_id.as_deref(),
                        client_has_local_history,
                        history_base,
                        allow_session_takeover,
                        &mut self.client_selfdev,
                        &mut self.client_session_id,
                        &self.client_connection_id,
                        &self.agent,
                        &self.provider,
                        &mut self.registry,
                        self.control.sessions,
                        &self.shutdown_signals,
                        self.control.soft_interrupt_queues,
                        self.control.client_connections,
                        &self.client_debug_state,
                        self.control.swarm_members,
                        self.control.swarms_by_id,
                        self.control.file_touch,
                        self.control.channel_subscriptions,
                        self.control.channel_subscriptions_by_session,
                        self.control.swarm_plans,
                        self.control.swarm_coordinators,
                        &self.client_count,
                        &self.writer,
                        &self.server_name,
                        &self.server_icon,
                        &self.client_event_tx,
                        self.control.mcp_pool,
                        self.control.event_history,
                        self.control.event_counter,
                        self.control.swarm_event_tx,
                        self.supports_pdf_panels,
                        self.supports_turn_identity,
                    ),
                )
                .await?;
                self.session_control = refresh_session_control_handle(
                    &self.client_session_id,
                    &self.agent,
                    &self.shutdown_signals,
                    self.control.soft_interrupt_queues,
                )
                .await;
                if self.client_session_id == target_session_id {
                    tool::client_approval::bound(&target_session_id, &self.stdin_req_tx);
                    self.deliver_reload_completions(queued);
                    self.finish_subscribe(id, subscribe_working_dir, selfdev, false)
                        .await;
                    if let Some(snapshot) = try_available_models_snapshot(&self.agent).await {
                        self.last_available_models_snapshot = Some(snapshot);
                    }
                } else {
                    crate::logging::warn(&format!(
                        "Target-aware subscribe failed to bind {} from temporary {}; closing temporary client connection {}",
                        target_session_id, pre_resume_session_id, self.client_connection_id
                    ));
                    return Ok(Dispatch::Disconnect);
                }
            } else {
                if self.provisional_session {
                    with_client_terminal_env(self.active_terminal_env.clone(), async {
                        self.agent.lock().await.activate_concurrency_tracking();
                    })
                    .await;
                }
                self.finish_subscribe(id, subscribe_working_dir, selfdev, true)
                    .await;
            }
        } else {
            if self.provisional_session
                && let Err(error) =
                    with_client_terminal_env(self.active_terminal_env.clone(), async {
                        let mut guard = self.agent.lock().await;
                        guard.activate_concurrency_tracking();
                        super::super::client_session::persist_new_execution_session(&mut guard)
                    })
                    .await
            {
                write_direct_event(
                    &self.writer,
                    &ServerEvent::Error {
                        id,
                        message: format!("Failed to persist new execution session: {error:#}"),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                )
                .await?;
                return Ok(Dispatch::Disconnect);
            }
            self.finish_subscribe(id, subscribe_working_dir, selfdev, true)
                .await;
            // GetHistory establishes the catalog baseline; building it here would delay first paint.
            self.last_available_models_snapshot = None;
        }
        // Explicit Subscribe pins override the attached session's stored pins.
        apply_subscribe_account_pins(&self.agent, &requested_account_pins, &self.client_event_tx)
            .await;
        send_pending_account_notices(&self.agent, &self.client_event_tx);
        refresh_session(
            self.control.sessions,
            self.control.client_connections,
            &self.client_session_id,
        )
        .await;
        if requested_ask_user {
            tool::ask_user_route::touch(&self.client_connection_id);
        }
        if requested_continuation {
            crate::server::runtime_ssh_loops::initialize_remote_session(
                &self.client_session_id,
                crate::config::config().features.auto_poke,
            )?;
        }
        crate::server::account_startup::registered(
            &mut self.startup_accounts,
            &self.client_session_id,
            self.control.sessions.turn_observer(&self.client_session_id),
        );
        self.client_subscribed = true;
        self.provisional_session = false;
        Ok(Dispatch::Handled)
    }

    async fn finish_subscribe(
        &mut self,
        id: u64,
        subscribe_working_dir: Option<String>,
        selfdev: Option<bool>,
        register_mcp_tools: bool,
    ) {
        with_client_terminal_env(
            self.active_terminal_env.clone(),
            handle_subscribe(
                id,
                subscribe_working_dir,
                selfdev,
                register_mcp_tools,
                &mut self.client_selfdev,
                &self.client_session_id,
                &self.client_connection_id,
                &self.friendly_name,
                &self.agent,
                &self.registry,
                self.swarm_enabled,
                self.control.swarm_members,
                self.control.swarms_by_id,
                self.control.channel_subscriptions,
                self.control.channel_subscriptions_by_session,
                self.control.swarm_plans,
                self.control.swarm_coordinators,
                &self.client_event_tx,
                self.control.mcp_pool,
                self.control.event_history,
                self.control.event_counter,
                self.control.swarm_event_tx,
                self.control.sessions,
                self.control.soft_interrupt_queues,
            ),
        )
        .await;
    }
}
