// Purpose: Pair a test device and drive the gateway over WebSocket.
// Invariants: Only the transport scenarios use this client. Every read is bounded.
// Outbound module/file tree:
// tests/e2e/test_support/websocket_client.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: hex [test]
// ├── external: serde_json [test]
// ├── external: sha2 [test]
// ├── external: std [test]
// ├── external: tokio-tungstenite [test]
// ├── src/lib.rs
// └── tests/e2e/test_support/mod.rs
use super::*;

pub(super) fn pair_test_device(token: &str) -> Result<()> {
    let mut registry = jcode::gateway::DeviceRegistry::load();
    let now = chrono::Utc::now().to_rfc3339();
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest;
    hasher.update(token.as_bytes());
    let token_hash = format!("sha256:{}", hex::encode(hasher.finalize()));
    registry.devices.retain(|d| d.id != "test-device-ws");
    registry.devices.push(jcode::gateway::PairedDevice {
        id: "test-device-ws".to_string(),
        name: "WS Test Device".to_string(),
        token_hash,
        apns_token: None,
        paired_at: now.clone(),
        last_seen: now,
    });
    registry.save()
}

pub(super) struct WsTestClient {
    stream: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl WsTestClient {
    pub(super) async fn connect(port: u16, token: &str) -> Result<Self> {
        let mut request = format!("ws://127.0.0.1:{port}/ws").into_client_request()?;
        request
            .headers_mut()
            .insert("Authorization", format!("Bearer {token}").parse()?);
        let (stream, _) = connect_async(request).await?;
        Ok(Self { stream, next_id: 1 })
    }

    async fn send_request(&mut self, request: Request) -> Result<u64> {
        let id = request.id();
        let json = serde_json::to_string(&request)?;
        self.stream.send(WsMessage::Text(json)).await?;
        Ok(id)
    }

    pub(super) async fn subscribe(&mut self) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let working_dir = std::env::current_dir()?.to_string_lossy().into_owned();
        self.send_request(Request::Subscribe {
            agent_profile_name: None,
            history_base: None,
            system_prompt: None,
            tool_allowlist: None,
            supports_pdf_panels: false,
            supports_user_response: false,
            supports_ask_user: false,
            supports_server_failover: false,
            supports_turn_identity: false,
            routes_tool_approvals: false,
            crash_on_disconnect: false,
            continue_on_disconnect: false,
            id,
            working_dir: Some(working_dir),
            selfdev: None,
            target_session_id: None,
            require_live: false,
            client_instance_id: None,
            client_name: None,
            mcp_servers: Default::default(),
            client_has_local_history: false,
            allow_session_takeover: false,
            terminal_env: Vec::new(),
            account_pins: Vec::new(),
            supports_session_accounts: false,
        })
        .await
    }

    pub(super) async fn get_history(&mut self) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        self.send_request(Request::GetHistory { id }).await
    }

    pub(super) async fn send_message(&mut self, content: &str) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        self.send_request(Request::Message {
            id,
            jarvis_voice: false,
            content: content.to_string(),
            images: vec![],
            system_reminder: None,
            active_skill: None,
            no_reply: false,
            typed: None,
        })
        .await
    }

    pub(super) async fn resume_session(&mut self, session_id: &str) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        self.send_request(Request::ResumeSession {
            id,
            session_id: session_id.to_string(),
            client_instance_id: None,
            client_name: None,
            client_has_local_history: false,
            allow_session_takeover: false,
        })
        .await
    }

    async fn read_event(&mut self) -> Result<ServerEvent> {
        loop {
            let msg = timeout(Duration::from_secs(5), self.stream.next())
                .await?
                .ok_or_else(|| anyhow::anyhow!("websocket disconnected"))??;
            match msg {
                WsMessage::Text(text) => return Ok(serde_json::from_str(&text)?),
                WsMessage::Ping(data) => {
                    self.stream.send(WsMessage::Pong(data)).await?;
                }
                WsMessage::Pong(_) => continue,
                WsMessage::Close(_) => anyhow::bail!("websocket closed"),
                other => anyhow::bail!("unexpected websocket message: {other:?}"),
            }
        }
    }
}

pub(super) async fn collect_until_done_ws(
    client: &mut WsTestClient,
    target_id: u64,
) -> Result<Vec<ServerEvent>> {
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let event = client.read_event().await?;
        let is_done = matches!(event, ServerEvent::Done { id } if id == target_id);
        events.push(event);
        if is_done {
            return Ok(events);
        }
    }
    anyhow::bail!("timed out waiting for done event {target_id} over websocket")
}

pub(super) async fn collect_until_history_ws(
    client: &mut WsTestClient,
    target_id: u64,
) -> Result<Vec<ServerEvent>> {
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let event = client.read_event().await?;
        let is_target_history = matches!(event, ServerEvent::History { id, .. } if id == target_id);
        events.push(event);
        if is_target_history {
            return Ok(events);
        }
    }
    anyhow::bail!("timed out waiting for history event {target_id} over websocket")
}
