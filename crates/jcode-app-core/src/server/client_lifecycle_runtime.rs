//! Purpose: Route attached runtime commands and launch authorized loop continuations.
//! Invariants: Bind metadata to the authenticated attachment. Transfer reservations to spawned MCP and usage work and allow only loop commands to launch prompts after releasing the Agent guard.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/server/account_startup.rs
//! ├── crates/jcode-app-core/src/server/account_usage.rs
//! ├── crates/jcode-app-core/src/server/client_actions.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_session.rs
//! ├── crates/jcode-app-core/src/server/request_watchdog.rs
//! ├── crates/jcode-app-core/src/server/runtime_commands.rs
//! ├── crates/jcode-app-core/src/server/runtime_mcp.rs
//! ├── crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
//! ├── crates/jcode-app-core/src/server/runtime_ssh_host.rs
//! ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
//! ├── crates/jcode-app-core/src/server/runtime_ssh_sessions.rs
//! ├── crates/jcode-app-core/src/server/session_metadata.rs
//! ├── crates/jcode-app-core/src/server/state.rs
//! ├── crates/jcode-app-core/src/turn_cancel_registry.rs
//! ├── crates/jcode-base/src/bus.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/runtime_activity.rs
//! ├── crates/jcode-base/src/subscription_api.rs
//! ├── crates/jcode-base/src/subscription_catalog.rs
//! ├── external: anyhow [runtime]
//! ├── external: jcode_harness_api [runtime]
//! └── external: serde_json [runtime]
use super::*;

impl Connection<'_> {
    pub(super) async fn dispatch_runtime(
        &mut self,
        request: Request,
        activity: &mut Option<crate::runtime_activity::ActivityReservation>,
    ) -> Result<Dispatch> {
        match request {
            request @ Request::RuntimeCommand { .. }
                if crate::server::account_startup::handle_attached(
                    &request,
                    &self.startup_accounts,
                    &mut self.cli_accounts,
                    self.control.sessions,
                    &self.agent,
                    &self.client_connection_id,
                    self.current_client_instance_id.as_deref(),
                    &self.client_session_id,
                    &self.client_event_tx,
                ) => {}

            Request::RuntimeCommand { id, command, args } if command == "mcp" => {
                crate::server::runtime_mcp::spawn_control(
                    id,
                    args,
                    &self.client_session_id,
                    &self.client_connection_id,
                    &self.agent,
                    &self.registry,
                    self.control.sessions,
                    self.control.client_connections,
                    self.control.swarm_members,
                    &self.client_event_tx,
                    self.active_terminal_env.clone(),
                    &self.mcp_control_slots,
                    activity.take(),
                );
            }
            Request::RuntimeCommand { id, command, args } if command == "usage" => {
                crate::server::account_usage::request_runtime_usage(
                    id,
                    args,
                    self.client_event_tx.clone(),
                    activity.take(),
                    self.client_connection_id.clone(),
                    self.client_session_id.clone(),
                    Arc::clone(self.control.client_connections),
                );
            }
            Request::RuntimeCommand { id, command, args } => {
                let result = self.execute_runtime(id, &command, &args).await;
                match result {
                    Ok((mut data, message)) if !data.is_null() => {
                        // Only the server loop implementation can supply a
                        // launch item. Never dispatch arbitrary response data
                        // from an unrelated runtime command as a model prompt.
                        let next_prompt = if crate::server::runtime_ssh_loops::handles(&command) {
                            data.as_object_mut()
                                .and_then(|object| object.remove("next_prompt"))
                                .and_then(|value| value.as_str().map(str::to_owned))
                        } else {
                            None
                        };
                        if next_prompt.is_some() {
                            data["started"] = serde_json::json!(true);
                        }
                        self.send_event(ServerEvent::RuntimeCommandResult {
                            id,
                            command,
                            data,
                            message,
                        });
                        if let Some(content) = next_prompt {
                            // The runtime command has returned and dropped its
                            // Agent guard. Reuse the actual message lifecycle:
                            // processing state, task ownership, fanout, cancel,
                            // failover, completion and disconnected continuation.
                            if self.provisional_session {
                                with_client_terminal_env(self.active_terminal_env.clone(), async {
                                    self.agent.lock().await.activate_concurrency_tracking();
                                })
                                .await;
                                self.provisional_session = false;
                            }
                            if !self.client_is_processing
                                && self.continue_on_disconnect
                                && let Ok(mut guard) = self.agent.try_lock()
                            {
                                guard.set_stdin_request_tx(self.stdin_req_tx.clone());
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
                                    content,
                                    images: Vec::new(),
                                    system_reminder: None,
                                    active_skill: None,
                                    server_failover: true,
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
                    }
                    Ok(_) => {}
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

            _ => unreachable!("only runtime requests are dispatched here"),
        }
        Ok(Dispatch::Handled)
    }

    async fn execute_runtime(
        &mut self,
        id: u64,
        command: &str,
        args: &[String],
    ) -> Result<(serde_json::Value, String)> {
        if session_metadata::handles(command) {
            return session_metadata::execute(
                command,
                args,
                session_metadata::AttachedMetadataContext {
                    peer: &self.metadata_peer,
                    subscribed: self.client_subscribed,
                    connection_id: &self.client_connection_id,
                    session_id: &self.client_session_id,
                    agent: &self.agent,
                    sessions: self.control.sessions,
                    connections: self.control.client_connections,
                },
            )
            .await;
        }
        // Stop/status must remain available while a loop's model or
        // tool turn owns the Agent mutex.
        let loop_busy = crate::server::runtime_ssh_loops::handles(command)
            && (self.client_is_processing
                || crate::turn_cancel_registry::has_active_turn(&self.client_session_id));
        if let Some(result) = crate::server::runtime_ssh_loops::control_for_turn(
            &self.client_session_id,
            command,
            args,
            loop_busy,
        )? {
            return Ok(result);
        }
        if command == "provider_tasks" {
            return crate::server::runtime_commands::provider_tasks(
                self.session_control.provider_handle(),
                args,
            )
            .await;
        }
        // The tasks dialog stops a shell mid-turn, so this cannot wait for the Agent lock.
        if command == "background_cancel" {
            return crate::server::runtime_commands::background_cancel(
                &self.client_session_id,
                args,
            )
            .await;
        }
        // Supplemental SSH/cloud commands intentionally precede the shared
        // enum parser so new host workflows do not require a wire-enum release.
        if crate::server::runtime_ssh_sessions::handles(command)
            || crate::server::runtime_ssh_loops::handles(command)
            || crate::server::runtime_ssh_accounts::handles(command)
            || crate::server::runtime_ssh_host::handles(command)
        {
            if loop_busy {
                anyhow::bail!(
                    "Session is busy. Stop/status are available now. Start or resume after the current turn."
                );
            }
            let mut guard = self.agent.try_lock().map_err(|_| {
                anyhow::anyhow!("Session is busy. Retry this command after the current turn.")
            })?;
            if crate::server::runtime_ssh_sessions::handles(command) {
                return crate::server::runtime_ssh_sessions::execute(&mut guard, command, args)
                    .await;
            }
            if crate::server::runtime_ssh_loops::handles(command) {
                return crate::server::runtime_ssh_loops::execute(&mut guard, command, args).await;
            }
            if crate::server::runtime_ssh_accounts::handles(command) {
                return crate::server::runtime_ssh_accounts::execute(&mut guard, command, args)
                    .await;
            }
            return crate::server::runtime_ssh_host::execute(&mut guard, command, args).await;
        }
        let parsed: jcode_harness_api::RuntimeCommand =
            serde_json::from_value(serde_json::json!(command))?;
        if parsed == jcode_harness_api::RuntimeCommand::Agent && !args.is_empty() {
            if self.client_is_processing
                || crate::turn_cancel_registry::has_active_turn(&self.client_session_id)
            {
                send_agent_busy_error(
                    id,
                    "change agent profile",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.client_event_tx,
                );
                return Ok((serde_json::Value::Null, String::new()));
            }
            if reject_if_agent_busy_for_request(
                id,
                "change agent profile",
                &self.client_session_id,
                self.client_is_processing,
                &self.agent,
                &self.client_event_tx,
            ) {
                return Ok((serde_json::Value::Null, String::new()));
            }
        }
        if parsed == jcode_harness_api::RuntimeCommand::ServerReload {
            if !args.is_empty() {
                anyhow::bail!(
                    "Server reload accepts no arguments. Forced reload is intentionally not exposed."
                );
            }
            self.send_event(ServerEvent::RuntimeCommandResult { id, command: command.to_owned(),
                            data: serde_json::json!({"requested": true, "force": false}),
                            message: "Requested a state-preserving server upgrade if a newer binary is available. Watch reload progress for completion.".into() });
            handle_reload(
                id,
                false,
                &self.client_session_id,
                &self.agent,
                self.control.swarm_members,
                &self.client_event_tx,
            )
            .await;
            return Ok((serde_json::Value::Null, String::new()));
        }
        if matches!(
            parsed,
            jcode_harness_api::RuntimeCommand::Continue
                | jcode_harness_api::RuntimeCommand::ResumeAll
        ) {
            if !args.is_empty() {
                anyhow::bail!("This command accepts no arguments");
            }
            let (tx, mut rx) = mpsc::unbounded_channel();
            crate::server::client_actions::handle_resume_all_sessions(
                id,
                self.control.sessions,
                self.control.swarm_members,
                self.control.swarms_by_id,
                self.control.event_history,
                self.control.event_counter,
                self.control.swarm_event_tx,
                &tx,
                Some(&crate::server::SwarmState {
                    members: Arc::clone(self.control.swarm_members),
                    swarms_by_id: Arc::clone(self.control.swarms_by_id),
                    plans: Arc::clone(self.control.swarm_plans),
                    coordinators: Arc::clone(self.control.swarm_coordinators),
                }),
            )
            .await;
            while let Ok(event) = rx.try_recv() {
                if let ServerEvent::ResumeAllResult {
                    resumed,
                    skipped,
                    message,
                    resumed_sessions,
                    ..
                } = event
                {
                    return Ok((
                        serde_json::json!({"resumed": resumed, "skipped": skipped, "resumed_sessions": resumed_sessions}),
                        message,
                    ));
                }
            }
            anyhow::bail!("Runtime did not report continuation outcome");
        }
        if parsed == jcode_harness_api::RuntimeCommand::RefreshModelList {
            if !args.is_empty() {
                anyhow::bail!("This command accepts no arguments");
            }
            self.provider.refresh_model_catalog().await?;
            crate::bus::Bus::global().publish_models_updated();
            let guard = self.agent.try_lock().map_err(|_| {
                anyhow::anyhow!(
                    "Catalog refreshed, but session is busy. Open the model picker after the turn."
                )
            })?;
            let data = serde_json::json!({"refreshed": true, "models": guard.available_models_for_switching(), "routes": guard.model_routes()});
            return Ok((data, "Provider model catalog refreshed.".into()));
        }
        if parsed == jcode_harness_api::RuntimeCommand::Swarm {
            if let Some(enabled) =
                crate::server::runtime_commands::boolean_action(args, self.swarm_enabled, false)?
            {
                if reject_if_agent_busy_for_request(
                    id,
                    "runtime_command",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok((serde_json::Value::Null, String::new()));
                }
                let (tx, mut rx) = mpsc::unbounded_channel();
                handle_set_feature(
                    id,
                    protocol::FeatureToggle::Swarm,
                    enabled,
                    &self.agent,
                    &self.client_session_id,
                    &self.friendly_name,
                    &mut self.swarm_enabled,
                    self.control.swarm_members,
                    self.control.swarms_by_id,
                    self.control.swarm_coordinators,
                    self.control.channel_subscriptions,
                    self.control.channel_subscriptions_by_session,
                    self.control.swarm_plans,
                    &tx,
                )
                .await;
                while let Ok(event) = rx.try_recv() {
                    if let ServerEvent::Error { message, .. } = event {
                        anyhow::bail!("{message}");
                    }
                }
            }
            let members = self.control.swarm_members.read().await;
            let member = members.get(&self.client_session_id);
            let data = serde_json::json!({"enabled": self.swarm_enabled, "config_default": crate::config::config().features.swarm,
                            "swarm_id": member.and_then(|m| m.swarm_id.as_deref()), "role": member.map(|m| &m.role)});
            return Ok((data.clone(), serde_json::to_string_pretty(&data)?));
        }
        if parsed == jcode_harness_api::RuntimeCommand::Subscription {
            if !args.is_empty() && args != ["status".to_string()] {
                anyhow::bail!("Usage: subscription [status]");
            }
            let data = if crate::subscription_catalog::has_credentials() {
                serde_json::to_value(crate::subscription_api::fetch_subscription_me().await?)?
            } else {
                serde_json::json!({"signed_in": false, "status": "not_signed_in"})
            };
            return Ok((data.clone(), serde_json::to_string_pretty(&data)?));
        }
        let mut guard = self.agent.try_lock().map_err(|_| {
            anyhow::anyhow!("Session is busy. Retry this runtime command after the current turn.")
        })?;
        crate::server::runtime_commands::execute(
            &mut guard,
            parsed,
            args,
            self.swarm_enabled,
            serde_json::Value::Null,
        )
        .await
    }
}
