// Purpose: Exercise explicit user-response support, deferred refresh and ask-user registration with attached renderers.
// Invariants: Check the live registry after attachment changes and use a bounded socket wait for expected events.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_response_capability_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_response_capability.rs
// ├── crates/jcode-app-core/src/server/client_response_registry_tests.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_response_capability_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// └── crates/jcode-app-core/src/server/client_response_registry_tests.rs
use super::socket_tests::{SdkCallbackProvider, sdk_socket_workflow};
use super::*;
use crate::server::client_session::response_capability::refresh_session;
use serde_json::{Value, json};

type Reader = BufReader<crate::transport::ReadHalf>;
type Writer = crate::transport::WriteHalf;

#[tokio::test]
async fn user_response_socket_registration_follows_explicit_capability() {
    sdk_socket_workflow(true, false, false).await;
}

#[tokio::test]
async fn user_response_deferred_refresh_reads_current_connections() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedReloadRecoveryEnv::new();
    let provider: Arc<dyn Provider> = Arc::new(SdkCallbackProvider::default());
    let session = crate::session::Session::create_with_id("capability-deferred".into(), None, None);
    let session_id = session.id.clone();
    let registry = Registry::new(provider.clone()).await;
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )));
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let connections = Arc::new(RwLock::new(HashMap::from([(
        "desktop".into(),
        ClientConnectionInfo {
            client_id: "desktop".into(),
            session_id: session_id.clone(),
            client_instance_id: None,
            debug_client_id: None,
            connected_at: Instant::now(),
            last_seen: Instant::now(),
            is_processing: false,
            current_tool_name: None,
            terminal_env: Vec::new(),
            supports_user_response: true,
            ask_user_tx: None,
            disconnect_tx: mpsc::unbounded_channel().0,
        },
    )])));
    for enabled_before_queue in [true, false] {
        let mut guard = agent.lock().await;
        guard
            .set_desktop_response_capability(enabled_before_queue)
            .await;
        connections
            .write()
            .await
            .get_mut("desktop")
            .unwrap()
            .supports_user_response = enabled_before_queue;
        // Refresh must return while the Agent is held, then read the new
        // connection snapshot when its deferred task finally acquires it.
        tokio::time::timeout(
            Duration::from_secs(1),
            refresh_session(&sessions, &connections, &session_id),
        )
        .await
        .expect("busy capability refresh blocked attachment");
        connections
            .write()
            .await
            .get_mut("desktop")
            .unwrap()
            .supports_user_response = !enabled_before_queue;
        drop(guard);
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let enabled = agent
                    .lock()
                    .await
                    .tool_names()
                    .await
                    .iter()
                    .any(|name| name == "user_response");
                if enabled != enabled_before_queue {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("deferred refresh replayed stale support");
    }
}

#[tokio::test]
async fn ask_user_registration_follows_an_attached_renderer() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedReloadRecoveryEnv::new();
    let provider: Arc<dyn Provider> = Arc::new(SdkCallbackProvider::default());
    let session = crate::session::Session::create_with_id("ask-user-capability".into(), None, None);
    let session_id = session.id.clone();
    let registry = Registry::new(provider.clone()).await;
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )));
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let (tui_tx, _tui_rx) = mpsc::unbounded_channel();
    let info = |id: &str, ask_user_tx| ClientConnectionInfo {
        client_id: id.into(),
        session_id: session_id.clone(),
        client_instance_id: None,
        debug_client_id: None,
        connected_at: Instant::now(),
        last_seen: Instant::now(),
        is_processing: false,
        current_tool_name: None,
        terminal_env: Vec::new(),
        supports_user_response: false,
        ask_user_tx,
        disconnect_tx: mpsc::unbounded_channel().0,
    };
    let connections = Arc::new(RwLock::new(HashMap::from([
        ("tui".to_string(), info("tui", Some(tui_tx.clone()))),
        ("sdk".to_string(), info("sdk", None)),
    ])));
    let advertised = || async {
        agent
            .lock()
            .await
            .tool_names()
            .await
            .iter()
            .any(|name| name == "ask_user")
    };
    assert!(
        !advertised().await,
        "headless sessions must not offer ask_user"
    );
    let routes_to = |tx: &mpsc::UnboundedSender<crate::tool::ClientInputRequest>| {
        crate::tool::ask_user_route::current(&session_id).is_some_and(|c| c.same_channel(tx))
    };
    let disconnect = |id: &'static str| {
        crate::server::client_session::response_capability::disconnect(
            &sessions,
            &connections,
            id,
            &session_id,
        )
    };
    refresh_session(&sessions, &connections, &session_id).await;
    assert!(advertised().await);
    assert!(routes_to(&tui_tx), "questions route to the renderer");

    // A second TUI attaches while a turn holds the Agent: the route must move
    // now, not when the turn ends.
    let turn = agent.lock().await;
    let (second_tx, _second_rx) = mpsc::unbounded_channel();
    connections
        .write()
        .await
        .insert("second".into(), info("second", Some(second_tx.clone())));
    tokio::time::timeout(
        Duration::from_secs(1),
        refresh_session(&sessions, &connections, &session_id),
    )
    .await
    .expect("refresh blocked on the busy Agent");
    assert!(routes_to(&second_tx), "the latest attachment is asked");
    // Typing in the first terminal makes it the one to ask.
    crate::tool::ask_user_route::touch("tui");
    assert!(routes_to(&tui_tx));
    tokio::time::timeout(Duration::from_secs(1), disconnect("tui"))
        .await
        .expect("disconnect blocked on the busy Agent");
    assert!(routes_to(&second_tx), "a detached TUI is never asked");
    drop(turn);

    disconnect("second").await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while advertised().await {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ask_user stayed advertised with no renderer attached");
    assert!(crate::tool::ask_user_route::current(&session_id).is_none());
}

async fn send(writer: &mut Writer, value: Value) {
    writer
        .write_all(format!("{value}\n").as_bytes())
        .await
        .unwrap();
}

async fn until(reader: &mut Reader, predicate: impl Fn(&ServerEvent) -> bool) -> ServerEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).await.unwrap() > 0);
            let event: ServerEvent = serde_json::from_str(&line).unwrap();
            assert!(!matches!(event, ServerEvent::Error { .. }), "{event:?}");
            if predicate(&event) {
                return event;
            }
        }
    })
    .await
    .expect("capability socket event timeout")
}

async fn done(reader: &mut Reader, writer: &mut Writer, value: Value) {
    let id = value["id"].as_u64().unwrap();
    send(writer, value).await;
    until(
        reader,
        |event| matches!(event, ServerEvent::Done { id: actual } if *actual == id),
    )
    .await;
    // Done may be queued before the server finishes attachment bookkeeping.
    // A same-transport read-only request is an ordering barrier for other clients.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            send(writer, json!({"type":"list_tools","id":901})).await;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                let event: ServerEvent = serde_json::from_str(&line).unwrap();
                match event {
                    ServerEvent::Tools { id: 901, .. } => return,
                    ServerEvent::Error {
                        id: 901, message, ..
                    } if message == "Session is busy" => {
                        // Deferred MCP reconciliation may briefly own the Agent.
                        tokio::task::yield_now().await;
                        break;
                    }
                    ServerEvent::Error { .. } => panic!("{event:?}"),
                    _ => {}
                }
            }
        }
    })
    .await
    .expect("attachment catalog did not settle");
}

async fn catalog(reader: &mut Reader, writer: &mut Writer, enabled: bool) {
    send(writer, json!({"type":"list_tools","id":900})).await;
    let ServerEvent::Tools { tools, .. } = until(reader, |event| {
        matches!(event, ServerEvent::Tools { id: 900, .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(
        tools.iter().any(|tool| tool.name == "user_response"),
        enabled
    );
}

async fn connection_count(
    connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    expected: usize,
) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while connections.read().await.len() != expected {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("connection transition timeout");
}

fn write_mcp_config(project: &std::path::Path, marker: &str) {
    std::fs::create_dir_all(project.join(".jcode")).unwrap();
    std::fs::write(
        project.join(".jcode/mcp.json"),
        json!({"mcpServers":{marker:{"command":"must-not-run","disabled":true}}}).to_string(),
    )
    .unwrap();
}

async fn mcp_servers(registry: &Registry, session_id: &str, directory: &std::path::Path) -> String {
    registry
        .execute(
            "mcp",
            json!({"action":"list"}),
            crate::tool::ToolContext {
                session_id: session_id.into(),
                message_id: "registry-isolation".into(),
                tool_call_id: "mcp-list".into(),
                working_dir: Some(directory.to_owned()),
                stdin_request_tx: None,
                graceful_shutdown_signal: None,
                execution_mode: crate::tool::ToolExecutionMode::Direct,
            },
        )
        .await
        .unwrap()
        .output
}

#[path = "client_response_registry_tests.rs"]
mod registry_tests;
