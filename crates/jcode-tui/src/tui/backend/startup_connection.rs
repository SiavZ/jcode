// Purpose: Open the daemon stream, negotiate SSH readiness, subscribe and confirm startup account selection.
// Invariants: Require a matching bounded SSH Pong, preserve buffered events and keep disk usage hydration off the async loop.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/backend/startup_connection.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/startup_accounts.rs
// ├── crates/jcode-tui/src/tui/backend_protocol_io.rs
// ├── crates/jcode-tui/src/tui/cloud_latency.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/remote_diff.rs
// ├── external: anyhow [runtime]
// ├── external: rand [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/backend/startup_connection.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/tests/frames.rs
// └── crates/jcode-tui/src/tui/backend_tests.rs
use super::*;
impl RemoteConnection {
    #[allow(clippy::too_many_arguments)]
    pub async fn connect_with_startup_profile(
        resume_session: Option<&str>,
        client_instance_id: Option<&str>,
        client_has_local_history: bool,
        history_base: Option<crate::protocol::HistoryBase>,
        allow_session_takeover: bool,
        remote_working_dir: Option<&str>,
        agent_profile_name: Option<&str>,
        startup: Option<Arc<StartupAccounts>>,
    ) -> Result<Self> {
        if resume_session.is_some() && agent_profile_name.is_some() {
            anyhow::bail!("--agent cannot be used when resuming or attaching to a session");
        }
        let mut timing = crate::tui::cloud_latency::Span::new("connect");
        timing.operation("socket_connect");
        let connect_start = Instant::now();
        let socket_connect_start = Instant::now();
        let socket_path = server::socket_path();
        let stream = Stream::connect(&socket_path).await?;
        let socket_connect_ms = socket_connect_start.elapsed().as_millis();
        let (reader, writer) = stream.into_split();
        let quota_setup_start = Instant::now();
        // Quotas for headed clients belong to this daemon connection. Clear
        // previous/local snapshots before any startup account rows are drawn.
        let usage_generation = crate::usage::clear_remote_account_usage();
        if !crate::tui::is_ssh_remote() {
            Self::spawn_usage_hydration(move || {
                crate::usage::hydrate_remote_account_usage_for_generation(
                    &socket_path,
                    usage_generation,
                )
            });
        }

        let quota_setup_ms = quota_setup_start.elapsed().as_millis();
        let connection_setup_start = Instant::now();
        let mut conn = Self {
            reader: BufReader::new(reader),
            writer: Arc::new(Mutex::new(writer)),
            outbound: std::sync::Mutex::new(None),
            outbound_pending: Default::default(),
            _dummy_peer: None,
            session_id: None,
            cloud_authority: None,
            screen_feed: None,
            jarvis_tools_configured: false,
            local_tools_request: None,
            cloud_callbacks: Vec::new(),
            client_instance_id: client_instance_id.map(str::to_string),
            // Keep reattached turn Done distinct from bootstrap acknowledgments.
            next_request_id: (rand::random::<u64>() & ((1_u64 << 62) - 1)) | (1_u64 << 62),
            pending_runtime_commands: Default::default(),
            control_done_ids: Default::default(),
            deferred_events: Default::default(),
            request_timings: Default::default(),
            tool_diff: RemoteDiffTracker::default(),
            read_buffer: Vec::new(),
            read_buffer_scan_start: 0,
            #[cfg(test)]
            protocol_bytes_scanned: 0,
            has_loaded_history: false,
            server_accepts_focus: false,
            server_accepts_video: None,
            server_accepts_rewind: false,
            server_accepts_compact_focus: false,
            reported_focus: None,
            last_account_usage_poll: None,
            call_output_tokens_seen: 0,
        };

        let connection_setup_ms = connection_setup_start.elapsed().as_millis();
        timing.operation("ssh_ready");
        let ssh_ready_start = Instant::now();
        // The local SSH adapter accepts before OpenSSH authenticates. A Unix
        // connect/write alone must not reset reconnect backoff or show success.
        if crate::tui::is_ssh_remote() {
            conn.verify_ssh_ready(Duration::from_secs(35)).await?;
        }

        let ssh_ready_ms = ssh_ready_start.elapsed().as_millis();
        // Subscribe to events
        timing.operation("subscribe");
        let subscribe_start = Instant::now();
        let (working_dir, selfdev) = crate::tui::subscribe_metadata(remote_working_dir);
        let startup_capture = match startup.as_ref() {
            Some(startup) => Some(
                conn.capture_startup_accounts(startup, resume_session)
                    .await?,
            ),
            None => None,
        };
        let resume_target = resume_session
            .filter(|session_id| {
                crate::tui::is_ssh_remote()
                    || crate::session::session_exists(session_id)
                    || crate::session::has_reload_handoff(session_id)
            })
            .map(|session_id| session_id.to_string());
        let resume_target = startup_capture
            .as_ref()
            .map(|(_, session, _)| session.clone())
            .unwrap_or(resume_target);
        let subscribe_id = conn.next_request_id;
        let (account_pins, supports_session_accounts) = take_subscribe_account_fields();
        conn.send_request(Request::Subscribe {
            tool_allowlist: None,
            agent_profile_name: agent_profile_name.map(str::to_owned),
            system_prompt: None,
            supports_pdf_panels: false,
            supports_user_response: false,
            supports_ask_user: true,
            supports_server_failover: false,
            supports_turn_identity: true,
            routes_tool_approvals: false,
            id: conn.next_request_id,
            working_dir,
            selfdev,
            target_session_id: resume_target.clone(),
            require_live: false,
            client_instance_id: conn.client_instance_id.clone(),
            client_has_local_history: client_has_local_history && !crate::tui::is_ssh_remote(),
            history_base: subscribe_history_base(history_base, crate::tui::is_ssh_remote()),
            allow_session_takeover,
            crash_on_disconnect: false,
            continue_on_disconnect: crate::tui::is_ssh_remote(),
            terminal_env: if crate::tui::is_ssh_remote() {
                Vec::new()
            } else {
                crate::terminal_launch::snapshot_client_terminal_env()
            },
            // Filled once from `--account`; the TUI handles
            // `session_account_changed`.
            account_pins,
            supports_session_accounts,
            client_name: None,
            mcp_servers: Default::default(),
        })
        .await?;
        let subscribe_ms = subscribe_start.elapsed().as_millis();
        conn.next_request_id += 1;

        // If resuming a session, the target-aware Subscribe attaches directly to
        // that session and returns History, so avoid a second bootstrap request.
        timing.operation("bootstrap_request");
        let bootstrap_request_start = Instant::now();
        let mut bootstrap_request = "get_history";
        let history_id = if resume_target.is_none() {
            conn.next_request_id
        } else {
            subscribe_id
        };
        if resume_target.is_none() {
            conn.send_request(Request::GetHistory {
                id: conn.next_request_id,
            })
            .await?;
            conn.next_request_id += 1;
        } else {
            bootstrap_request = "subscribe_resume";
        }
        if let Some((request, expected, bytes)) = startup_capture {
            conn.finish_startup_accounts(
                &request,
                expected.as_deref(),
                subscribe_id,
                history_id,
                bytes,
            )
            .await?;
        }
        // Avoid a reconnect/reload thundering herd: every headed client used to
        // request the full expanded model catalog immediately after attach. On
        // large OpenRouter catalogs this is ~800KB per client and can make many
        // TUI processes parse/render at once, which showed up as multi-second
        // draw stalls during scrolling. The TUI hydrates the persisted remote
        // catalog cache for normal `/model` use; explicit refresh paths still
        // request fresh catalog data when needed.
        if jcode_env::var_os("JCODE_REMOTE_BOOTSTRAP_MODEL_CATALOG").is_some() {
            conn.send_request(Request::GetModelCatalog {
                subscribe_usage_updates: true,
                id: conn.next_request_id,
            })
            .await?;
            conn.next_request_id += 1;
        }

        let bootstrap_request_ms = bootstrap_request_start.elapsed().as_millis();

        crate::logging::info(&format!(
            "[TIMING] remote connect: socket={}ms, quota_setup={}ms, connection_setup={}ms, ssh_ready={}ms, subscribe={}ms, bootstrap_request={}ms, total={}ms, resumed={}, request={}",
            socket_connect_ms,
            quota_setup_ms,
            connection_setup_ms,
            ssh_ready_ms,
            subscribe_ms,
            bootstrap_request_ms,
            connect_start.elapsed().as_millis(),
            resume_session.is_some(),
            bootstrap_request,
        ));

        timing.operation("complete");
        timing.finish("ok");
        Ok(conn)
    }
}

impl RemoteConnection {
    pub(super) async fn verify_ssh_ready(&mut self, deadline: Duration) -> Result<()> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        tokio::time::timeout(deadline, async {
            self.send_request(Request::Ping { id }).await?;
            // Before Subscribe, only our Pong is valid. Bound the frame and
            // preserve bytes buffered after its newline for the event reader.
            let mut frame = Vec::new();
            loop {
                let available = self.reader.fill_buf().await?;
                if available.is_empty() {
                    anyhow::bail!("SSH transport closed before the remote daemon was ready");
                }
                let newline = available.iter().position(|byte| *byte == b'\n');
                let count = newline.map_or(available.len(), |index| index + 1);
                if frame.len() + count > 8192 {
                    anyhow::bail!("SSH readiness reply exceeds 8192 bytes");
                }
                frame.extend_from_slice(&available[..count]);
                self.reader.consume(count);
                if newline.is_some() {
                    break;
                }
            }
            match serde_json::from_slice::<ServerEvent>(&frame)? {
                ServerEvent::Pong {
                    id: reply_id,
                    native_ssh_protocol: Some(1),
                    ..
                } if reply_id == id => Ok(()),
                _ => anyhow::bail!("invalid SSH daemon readiness reply"),
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("SSH daemon readiness timed out"))?
    }

    /// Connect to the server
    pub async fn connect() -> Result<Self> {
        Self::connect_with_session(None, None, false, None, false, None).await
    }

    /// Connect to the server and optionally resume a specific session.
    ///
    /// When `client_has_local_history` is true, the client already restored the
    /// transcript locally and only needs lightweight session metadata from the server.
    pub async fn connect_with_session(
        resume_session: Option<&str>,
        client_instance_id: Option<&str>,
        client_has_local_history: bool,
        history_base: Option<crate::protocol::HistoryBase>,
        allow_session_takeover: bool,
        remote_working_dir: Option<&str>,
    ) -> Result<Self> {
        Self::connect_with_session_and_profile(
            resume_session,
            client_instance_id,
            client_has_local_history,
            history_base,
            allow_session_takeover,
            remote_working_dir,
            None,
        )
        .await
    }

    pub async fn connect_with_session_and_profile(
        resume_session: Option<&str>,
        client_instance_id: Option<&str>,
        client_has_local_history: bool,
        history_base: Option<crate::protocol::HistoryBase>,
        allow_session_takeover: bool,
        remote_working_dir: Option<&str>,
        agent_profile_name: Option<&str>,
    ) -> Result<Self> {
        Self::connect_with_startup_profile(
            resume_session,
            client_instance_id,
            client_has_local_history,
            history_base,
            allow_session_takeover,
            remote_working_dir,
            agent_profile_name,
            None,
        )
        .await
    }

    /// Advisory disk snapshots must not delay Subscribe/History or block the
    /// async runtime. The generation check in the importer gives live replies
    /// and subsequent connections precedence over a late disk read.
    pub(super) fn spawn_usage_hydration(
        hydrate: impl FnOnce() -> bool + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        crate::tui::cloud_latency::spawn_usage_hydration(hydrate)
    }
}
