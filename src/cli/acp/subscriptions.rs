//! Purpose: Establish ACP daemon subscriptions and restore session catalog snapshots.
//! Invariants: Subscription responses remain session scoped and buffered transport state is retained.
//! Outbound module/file tree:
//! src/cli/acp/subscriptions.rs
//! ├── src/cli/acp.rs
//! ├── src/cli/dispatch.rs
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/subscriptions.rs
//! └── src/cli/acp.rs
use super::*;
impl AcpRuntime {
    async fn ensure_daemon(&self) -> Result<()> {
        if super::super::dispatch::server_is_running().await {
            return Ok(());
        }
        super::super::dispatch::spawn_server(
            &self.provider_choice,
            self.model.as_deref(),
            self.provider_profile.as_deref(),
        )
        .await
    }
    async fn connect_daemon(&self) -> Result<(ReadHalf, WriteHalf)> {
        self.ensure_daemon().await?;
        Ok(crate::server::connect_socket(&crate::server::socket_path())
            .await?
            .into_split())
    }
    pub(super) async fn create_new_session(
        &self,
        cwd: PathBuf,
        mcp_servers: AcpMcpServers,
    ) -> Result<DaemonSession> {
        let (reader, writer) = self.connect_daemon().await?;
        self.create_new_session_connected(cwd, mcp_servers, reader, writer)
            .await
    }
    pub(super) async fn create_new_session_connected(
        &self,
        cwd: PathBuf,
        mcp_servers: AcpMcpServers,
        reader: ReadHalf,
        writer: WriteHalf,
    ) -> Result<DaemonSession> {
        let session = DaemonSession::new(String::new(), reader, writer, 2);
        session
            .send(&subscription(
                1,
                &cwd,
                None,
                mcp_servers.clone(),
                self.client.asks_user(),
                false,
            ))
            .await?;
        wait_for_done(&session, 1).await?;
        apply_host_tool_env(&session).await;
        let history = request_history(&session).await?;
        let catalog = request_model_catalog(&session).await?;
        let (id, mut state) = match history {
            ServerEvent::History {
                session_id,
                provider_name,
                provider_model,
                available_models,
                available_model_routes,
                reasoning_effort,
                ..
            } => (
                session_id,
                SessionUiState::from_history_fields(
                    provider_name,
                    provider_model,
                    available_models,
                    available_model_routes,
                    reasoning_effort,
                ),
            ),
            other => anyhow::bail!("expected history after session creation, got {other:?}"),
        };
        apply_catalog(&mut state, catalog);
        let mut session = session;
        session.session_id = id;
        session.ui_state = Mutex::new(state);
        session.mcp_servers = mcp_servers;
        Ok(session.with_working_dir(cwd))
    }
    pub(super) async fn attach_existing_session(
        &self,
        id: String,
        cwd: PathBuf,
        replay: bool,
        mcp_servers: AcpMcpServers,
    ) -> Result<DaemonSession> {
        let (reader, writer) = self.connect_daemon().await?;
        self.attach_existing_session_connected(id, cwd, replay, mcp_servers, reader, writer)
            .await
    }
    /// Attach only to copy the session: this connection never answers its
    /// approvals, so it must not become the host that is gone afterwards.
    pub(super) async fn attach_to_copy(&self, id: String, cwd: PathBuf) -> Result<DaemonSession> {
        let (reader, writer) = self.connect_daemon().await?;
        let session = self
            .attach_connected(id, cwd, false, Default::default(), reader, writer, false)
            .await?;
        permission::set_tool_approval(&session, false).await;
        Ok(session)
    }
    pub(super) async fn attach_existing_session_connected(
        &self,
        target: String,
        cwd: PathBuf,
        replay: bool,
        mcp_servers: AcpMcpServers,
        reader: ReadHalf,
        writer: WriteHalf,
    ) -> Result<DaemonSession> {
        let routes = self.routes_idle_approvals();
        self.attach_connected(target, cwd, replay, mcp_servers, reader, writer, routes)
            .await
    }
    #[allow(clippy::too_many_arguments)]
    async fn attach_connected(
        &self,
        target: String,
        cwd: PathBuf,
        replay: bool,
        mcp_servers: AcpMcpServers,
        reader: ReadHalf,
        writer: WriteHalf,
        mut routes_approvals: bool,
    ) -> Result<DaemonSession> {
        let mut session = DaemonSession::new(String::new(), reader, writer, 2);
        if let Some(old) = self.sessions.lock().await.get(&target) {
            session.adopt_reported_turn(old);
            routes_approvals |= old.prompt_running.load(Ordering::SeqCst);
        }
        session
            .send(&subscription(
                1,
                &cwd,
                Some(target.clone()),
                mcp_servers.clone(),
                self.client.asks_user(),
                routes_approvals,
            ))
            .await?;
        let mut id = target;
        let mut state = SessionUiState::default();
        let mut reload_recovery = None;
        let mut signals = Vec::new();
        let mut questions = Vec::new();
        let mut named_turn = false;
        loop {
            match session.read_event().await? {
                ServerEvent::Ack { .. } => {}
                signal if turn_signal::is_signal(&signal) => signals.push(signal),
                ServerEvent::History {
                    session_id,
                    messages,
                    provider_name,
                    provider_model,
                    available_models,
                    available_model_routes,
                    reasoning_effort,
                    was_interrupted,
                    reload_recovery: directive,
                    activity,
                    ..
                } => {
                    id = session_id.clone();
                    // The same rule the TUI and the harness bridge apply to a reattach History.
                    // A running continuation of another client is followed to its end.
                    reload_recovery = (!messages.is_empty()
                        && (directive
                            .as_ref()
                            .is_some_and(|directive| directive.accepted)
                            || !activity.is_some_and(|activity| activity.is_processing)))
                    .then(|| {
                        directive.or_else(|| {
                            crate::tool::selfdev::ReloadContext::recovery_directive(
                                None,
                                was_interrupted == Some(true),
                                "",
                                None,
                            )
                        })
                    })
                    .flatten()
                    .filter(|directive| !directive.continuation_message.trim().is_empty());
                    state = SessionUiState::from_history_fields(
                        provider_name,
                        provider_model,
                        available_models,
                        available_model_routes,
                        reasoning_effort,
                    );
                    if replay {
                        self.replay_history(&session_id, messages, &mcp_servers)
                            .await?;
                    }
                }
                // Answered once the session has its reader.
                question @ (ServerEvent::ToolApproval { .. }
                | ServerEvent::FullAccessCheck { .. }) => questions.push(question),
                ServerEvent::Done { id: 1 } => {
                    // Older daemons send the subscription's ModelChanged after Done.
                    // Its provider-only snapshot predates the account-aware catalog below.
                    state.confirmed_model_request = 1;
                    break;
                }
                ServerEvent::Error { id: 1, message, .. } => anyhow::bail!(message),
                other => {
                    named_turn |= matches!(
                        other,
                        ServerEvent::TurnState { .. } | ServerEvent::TurnStarted { .. }
                    );
                    if self.profile.is_extended() {
                        self.write_jcode_extension_event(&id, &other).await?;
                    }
                }
            }
        }
        if !named_turn && signals.is_empty() {
            signals.extend(session.close_unnamed_turn());
        }
        session.deferred_extend(questions);
        session.deferred_extend(signals);
        apply_host_tool_env(&session).await;
        apply_catalog(&mut state, request_model_catalog(&session).await?);
        session.session_id = id;
        session.ui_state = Mutex::new(state);
        session.mcp_servers = mcp_servers;
        session.reload_recovery = reload_recovery;
        Ok(session.with_working_dir(cwd))
    }
    pub(super) async fn replay_history(
        &self,
        id: &str,
        messages: Vec<crate::protocol::HistoryMessage>,
        mcp_servers: &AcpMcpServers,
    ) -> Result<()> {
        for (index, message) in messages.into_iter().enumerate() {
            // A tool replays as the updates it streamed live: call, input, result.
            if message.role == "tool"
                && let Some(call) = message.tool_data
            {
                let mut mapper =
                    EventMapper::new(id.to_owned(), self.profile).with_mcp_servers(mcp_servers);
                let events = [
                    ServerEvent::ToolStart {
                        id: call.id.clone(),
                        name: call.name.clone(),
                    },
                    ServerEvent::ToolInput {
                        id: Some(call.id.clone()),
                        delta: call.input.to_string(),
                    },
                    ServerEvent::ToolDone {
                        id: call.id,
                        name: call.name,
                        output: message.content,
                        error: None,
                    },
                ];
                for update in events.into_iter().flat_map(|event| mapper.map_event(event)) {
                    self.write_notification(
                        "session/update",
                        json!({"sessionId":id,"update":update}),
                    )
                    .await?;
                }
                continue;
            }
            let kind = if message.role == "user" {
                "user_message_chunk"
            } else {
                "agent_message_chunk"
            };
            // One stable messageId per message, so consecutive replies stay apart.
            let message_id = format!("{id}:history:{index}");
            self.write_notification("session/update",json!({"sessionId":id,"update":{"sessionUpdate":kind,"messageId":message_id,"content":{"type":"text","text":message.content}}})).await?;
        }
        Ok(())
    }
}
pub(super) fn apply_catalog(state: &mut SessionUiState, event: ServerEvent) {
    if let ServerEvent::History {
        provider_name,
        provider_model,
        available_models,
        available_model_routes,
        reasoning_effort,
        gateway_route,
        account_labels,
        ..
    } = event
    {
        // A resumed Claude Code session reports the instance separately from its display name.
        state.adopt_accounts(&account_labels);
        apply_model_catalog(
            state,
            provider_name,
            provider_model,
            available_models,
            available_model_routes,
            reasoning_effort,
        );
        if let Some(route) = gateway_route {
            state.select_route(Some(route));
        }
    }
}
fn subscription(
    id: u64,
    cwd: &std::path::Path,
    target_session_id: Option<String>,
    mcp_servers: AcpMcpServers,
    supports_ask_user: bool,
    routes_tool_approvals: bool,
) -> Request {
    Request::Subscribe {
        tool_allowlist: None,
        agent_profile_name: None,
        system_prompt: None,
        supports_pdf_panels: false,
        supports_user_response: false,
        // ask_user questions become ACP form elicitations (see client_requests).
        supports_ask_user,
        supports_server_failover: true,
        // `turn_started` marks a turn the daemon starts between prompts (wake_relay).
        supports_turn_identity: true,
        routes_tool_approvals,
        crash_on_disconnect: false,
        continue_on_disconnect: false,
        id,
        working_dir: Some(cwd.display().to_string()),
        selfdev: None,
        target_session_id,
        require_live: false,
        client_instance_id: Some("acp".into()),
        client_has_local_history: false,
        history_base: None,
        allow_session_takeover: false,
        terminal_env: crate::terminal_launch::snapshot_client_terminal_env(),
        account_pins: Vec::new(),
        supports_session_accounts: true,
        client_name: None,
        mcp_servers,
    }
}
