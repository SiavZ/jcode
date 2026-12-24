// Purpose: Run the same subscribe, message and resume scenario over the Unix socket and over WebSocket.
// Invariants: Both scenarios use the same mock response and wait until the reply is saved before they resume.
// Outbound module/file tree:
// tests/e2e/test_support/transport_scenarios.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// ├── tests/e2e/test_support/mod.rs
// └── tests/e2e/test_support/websocket_client.rs
use super::websocket_client::{
    WsTestClient, collect_until_done_ws, collect_until_history_ws, pair_test_device,
};
use super::*;

pub(crate) fn summarize_history_invariant(event: &ServerEvent) -> Option<String> {
    match event {
        ServerEvent::History {
            id,
            messages,
            provider_name,
            provider_model,
            available_models,
            available_model_routes,
            mcp_servers,
            skills,
            client_count,
            is_canary,
            upstream_provider,
            reasoning_effort,
            ..
        } => Some(format!(
            "history:{id}:messages={}:provider={}:model={}:available_models={:?}:routes={:?}:mcp={:?}:skills={:?}:client_count={:?}:is_canary={:?}:upstream={:?}:reasoning={:?}",
            messages.len(),
            provider_name.as_deref().unwrap_or(""),
            provider_model.as_deref().unwrap_or(""),
            available_models,
            available_model_routes,
            mcp_servers,
            skills,
            client_count,
            is_canary,
            upstream_provider,
            reasoning_effort,
        )),
        _ => None,
    }
}

pub(crate) struct TransportScenarioResult {
    pub(crate) subscribe_events: Vec<ServerEvent>,
    pub(crate) history_events: Vec<ServerEvent>,
    pub(crate) resume_events: Vec<ServerEvent>,
}

pub(crate) async fn run_unix_transport_scenario() -> Result<TransportScenarioResult> {
    let runtime_dir = short_runtime_dir(format!(
        "jcode-ws-e2e-unix-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&runtime_dir)?;
    let socket_path = runtime_dir.join("jcode.sock");
    let debug_socket_path = runtime_dir.join("jcode-debug.sock");

    let provider = MockProvider::new();
    provider.queue_response(vec![
        StreamEvent::ConnectionType {
            connection: "mock-stream".to_string(),
        },
        StreamEvent::TextDelta("Hello from mock".to_string()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
        StreamEvent::SessionId("provider-session-1".to_string()),
    ]);

    let provider: Arc<dyn jcode::provider::Provider> = Arc::new(provider);
    let server_instance =
        server::Server::new_with_paths(provider, socket_path.clone(), debug_socket_path.clone());
    let server_handle = tokio::spawn(async move { server_instance.run().await });

    let result = async {
        wait_for_socket(&socket_path).await?;
        let mut client = server::Client::connect_with_path(socket_path.clone()).await?;

        let subscribe_id = client.subscribe().await?;
        let subscribe_events = collect_until_done_unix(&mut client, subscribe_id).await?;

        let history_event = client.get_history_event().await?;
        let server_session_id = match &history_event {
            ServerEvent::History { session_id, .. } => session_id.clone(),
            other => anyhow::bail!("expected unix history event, got {other:?}"),
        };
        let history_events = vec![history_event];

        let message_id = client.send_message("hello over transport").await?;
        let mut message_events = Vec::new();
        let mut saw_message_done = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let event = timeout(Duration::from_secs(1), client.read_event()).await??;
            let is_done = matches!(event, ServerEvent::Done { id } if id == message_id);
            message_events.push(event);
            if is_done {
                saw_message_done = true;
                break;
            }
        }
        if !saw_message_done {
            let history = debug_run_command(debug_socket_path.clone(), "history", None)
                .await
                .unwrap_or_else(|e| format!("<history error: {e}>"));
            let last_response = debug_run_command(debug_socket_path.clone(), "last_response", None)
                .await
                .unwrap_or_else(|e| format!("<last_response error: {e}>"));
            let response_persisted = history.contains("Hello from mock")
                || (last_response != "last_response: none" && !last_response.trim().is_empty());
            if !response_persisted {
                let state = debug_run_command(debug_socket_path.clone(), "state", None)
                    .await
                    .unwrap_or_else(|e| format!("<state error: {e}>"));
                let logs = jcode_env::var_os("JCODE_HOME")
                    .and_then(|home| latest_log_excerpt(std::path::Path::new(&home)));
                let seen = message_events
                    .iter()
                    .map(|event| format!("{event:?}"))
                    .collect::<Vec<_>>()
                    .join(" | ");
                anyhow::bail!(
                    "unix message phase failed: timed out waiting for done event {message_id} over unix socket; seen events: {seen}\nstate={state}\nhistory={history}\nlast_response={last_response}\nlogs={}"
                    , logs.unwrap_or_else(|| "<no logs>".to_string())
                );
            }
        }

        // The assistant message persists asynchronously after `Done`. Poll the
        // live session history (the same `agent.messages()` that resume reads)
        // until both the user and assistant messages are present, so the resume
        // snapshot is deterministic across transports.
        let persist_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let messages = client.get_history().await?;
            if messages.len() >= 2 {
                break;
            }
            if Instant::now() >= persist_deadline {
                anyhow::bail!(
                    "unix: timed out waiting for assistant message to persist (history had {} message(s))",
                    messages.len()
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let resume_id = client.resume_session(&server_session_id).await?;
        let resume_events = collect_until_history_unix(&mut client, resume_id).await?;

        Ok::<_, anyhow::Error>(TransportScenarioResult {
            subscribe_events,
            history_events,
            resume_events,
        })
    }
    .await;

    abort_server_and_cleanup(&server_handle, &socket_path, &debug_socket_path);
    result
}

pub(crate) async fn run_websocket_transport_scenario() -> Result<TransportScenarioResult> {
    let runtime_dir = short_runtime_dir(format!(
        "jcode-ws-e2e-websocket-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&runtime_dir)?;
    let socket_path = runtime_dir.join("jcode.sock");
    let debug_socket_path = runtime_dir.join("jcode-debug.sock");
    let gateway_port = reserve_tcp_port()?;
    let ws_token = &"ab".repeat(32);
    pair_test_device(ws_token)?;

    let provider = MockProvider::new();
    provider.queue_response(vec![
        StreamEvent::ConnectionType {
            connection: "mock-stream".to_string(),
        },
        StreamEvent::TextDelta("Hello from mock".to_string()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
        StreamEvent::SessionId("provider-session-1".to_string()),
    ]);

    let provider: Arc<dyn jcode::provider::Provider> = Arc::new(provider);
    let server_instance =
        server::Server::new_with_paths(provider, socket_path.clone(), debug_socket_path.clone())
            .with_gateway_config(jcode::gateway::GatewayConfig {
                port: gateway_port,
                bind_addr: "127.0.0.1".to_string(),
                enabled: true,
            });
    let server_handle = tokio::spawn(async move { server_instance.run().await });

    let result = async {
        wait_for_socket(&socket_path).await?;
        wait_for_tcp_port(gateway_port).await?;
        let mut client = WsTestClient::connect(gateway_port, ws_token).await?;

        let subscribe_id = client.subscribe().await?;
        let subscribe_events = collect_until_done_ws(&mut client, subscribe_id).await?;

        let history_request_id = client.get_history().await?;
        let history_events = collect_until_history_ws(&mut client, history_request_id).await?;
        let server_session_id = history_events
            .iter()
            .find_map(|event| match event {
                ServerEvent::History { session_id, .. } => Some(session_id.clone()),
                _ => None,
            })
            .ok_or_else(|| anyhow::anyhow!("missing websocket history session id"))?;

        let message_id = client.send_message("hello over transport").await?;
        collect_until_done_ws(&mut client, message_id).await?;

        // Wait for the assistant message to persist (see the unix scenario): poll
        // the live history until both messages are present so the resume snapshot
        // matches across transports rather than racing async persistence.
        let persist_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let history_id = client.get_history().await?;
            let events = collect_until_history_ws(&mut client, history_id).await?;
            let message_count = events
                .iter()
                .find_map(|event| match event {
                    ServerEvent::History { messages, .. } => Some(messages.len()),
                    _ => None,
                })
                .unwrap_or(0);
            if message_count >= 2 {
                break;
            }
            if Instant::now() >= persist_deadline {
                anyhow::bail!(
                    "websocket: timed out waiting for assistant message to persist (history had {message_count} message(s))"
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let resume_id = client.resume_session(&server_session_id).await?;
        let resume_events = collect_until_history_ws(&mut client, resume_id).await?;

        Ok::<_, anyhow::Error>(TransportScenarioResult {
            subscribe_events,
            history_events,
            resume_events,
        })
    }
    .await;

    abort_server_and_cleanup(&server_handle, &socket_path, &debug_socket_path);
    result
}
