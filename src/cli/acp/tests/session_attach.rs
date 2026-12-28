// Purpose: Check failover metadata and forked sessions against a fake daemon.
// Invariants: AcpTestHome gives each test its own home and restores the environment.
// Outbound module/file tree:
// src/cli/acp/tests/session_attach.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── src/cli/acp/tests.rs
use super::*;
use std::ffi::OsString;

#[cfg(unix)]
#[tokio::test]
async fn acp_new_and_resumed_sessions_advertise_server_failover() {
    for resume in [false, true] {
        let (client, server) = tokio::net::UnixStream::pair().unwrap();
        let (reader, writer) = client.into_split();
        let daemon = tokio::spawn(async move {
            let (reader, mut writer) = server.into_split();
            let mut reader = BufReader::new(reader);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Request = serde_json::from_str(&line).unwrap();
            let Request::Subscribe {
                id,
                supports_server_failover,
                target_session_id,
                mcp_servers,
                ..
            } = request
            else {
                panic!("expected ACP subscription");
            };
            assert!(
                supports_server_failover,
                "ACP must delegate account failover to the daemon"
            );
            assert_eq!(target_session_id.as_deref(), resume.then_some("existing"));
            // session/new and session/load both hand the session's MCP servers
            // to the daemon session.
            assert_eq!(mcp_servers["t3-code"]["command"], "node");
            assert_eq!(
                mcp_servers["t3-code"]["env"]["T3_ACP_MCP_ENDPOINT"],
                "http://x"
            );
            // Stop after the subscription, without needing a live provider or daemon.
            let response = json!({"type": "error", "id": id, "message": "subscription captured"});
            writer
                .write_all(format!("{response}\n").as_bytes())
                .await
                .unwrap();
        });
        let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
        let cwd = PathBuf::from("/acp-test");
        let mcp_servers = acp_mcp_servers(&json!({"mcpServers": [{
            "name": "t3-code",
            "command": "node",
            "args": ["acp-mcp-bridge"],
            "env": [{"name": "T3_ACP_MCP_ENDPOINT", "value": "http://x"}],
        }]}))
        .unwrap();
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            if resume {
                runtime
                    .attach_existing_session_connected(
                        "existing".into(),
                        cwd,
                        false,
                        mcp_servers,
                        reader,
                        writer,
                    )
                    .await
            } else {
                runtime
                    .create_new_session_connected(cwd, mcp_servers, reader, writer)
                    .await
            }
        })
        .await
        .expect("ACP subscription timed out");
        daemon.await.unwrap();
        assert_eq!(
            result
                .err()
                .expect("mock daemon rejects subscription")
                .to_string(),
            "subscription captured"
        );
    }
}

struct AcpTestHome {
    _directory: tempfile::TempDir,
    previous_home: Option<OsString>,
    previous_runtime_dir: Option<OsString>,
}

impl AcpTestHome {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("ACP test home");
        let previous_home = jcode_env::var_os("JCODE_HOME");
        let previous_runtime_dir = jcode_env::var_os("JCODE_RUNTIME_DIR");
        crate::env::set_var("JCODE_HOME", directory.path());
        crate::env::set_var("JCODE_RUNTIME_DIR", directory.path().join("runtime"));
        Self {
            _directory: directory,
            previous_home,
            previous_runtime_dir,
        }
    }
}

impl Drop for AcpTestHome {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous_home {
            crate::env::set_var("JCODE_HOME", previous);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
        if let Some(previous) = &self.previous_runtime_dir {
            crate::env::set_var("JCODE_RUNTIME_DIR", previous);
        } else {
            crate::env::remove_var("JCODE_RUNTIME_DIR");
        }
    }
}

const FAKE_FORK_CHILD: &str = "session_fake_fork_child";

/// A daemon that serves each connection concurrently: a catalog request gets an
/// empty catalog, `split` the fixed child id, tool approval an old-daemon
/// rejection, and anything else `done`. The first `message` is reported.
#[cfg(unix)]
fn spawn_fake_acp_daemon(
    listener: tokio::net::UnixListener,
    account: Option<&'static str>,
) -> tokio::sync::oneshot::Receiver<Value> {
    let (prompt_tx, prompt_rx) = tokio::sync::oneshot::channel::<Value>();
    let prompt_tx = Arc::new(std::sync::Mutex::new(Some(prompt_tx)));
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let prompt_tx = Arc::clone(&prompt_tx);
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut reader = BufReader::new(reader);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        break;
                    }
                    let Ok(request) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if request["type"] == "message"
                        && let Some(tx) = prompt_tx.lock().unwrap().take()
                    {
                        let _ = tx.send(request.clone());
                    }
                    let Some(id) = request.get("id") else {
                        continue;
                    };
                    let response = match request["type"].as_str() {
                        Some("get_model_catalog") if account.is_some() => json!({
                            "type":"history", "id":id, "session_id":"fake", "messages":[],
                            "provider_name":"Claude Code", "provider_model":"claude-opus-5-6",
                            "account_labels":[{"provider":"claude-code","label":account,"pinned":true}]
                        }),
                        Some("get_model_catalog") => json!({
                            "type": "history",
                            "id": id,
                            "session_id": "fake",
                            "messages": [],
                        }),
                        Some("split") => json!({
                            "type": "split_response",
                            "id": id,
                            "new_session_id": FAKE_FORK_CHILD,
                            "new_session_name": "child",
                        }),
                        Some("set_tool_approval") => {
                            json!({"type": "error", "id": 0, "message": "unsupported"})
                        }
                        _ => json!({"type": "done", "id": id}),
                    };
                    if writer
                        .write_all(format!("{response}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
    });
    prompt_rx
}

#[cfg(unix)]
#[tokio::test]
async fn forked_session_accepts_a_prompt_on_the_requesting_connection() {
    let _guard = crate::storage::lock_test_env();
    let _home = AcpTestHome::new();
    let mut parent = crate::session::Session::create(None, None);
    parent.save_prepared().expect("save parent session");
    let parent_id = parent.id.clone();
    assert!(
        crate::session::session_exists(&parent_id),
        "parent session must be visible before forking"
    );

    let socket = crate::server::socket_path();
    std::fs::create_dir_all(socket.parent().expect("socket parent")).expect("runtime dir");
    let listener = tokio::net::UnixListener::bind(&socket).expect("bind fake daemon");
    let prompt_rx = spawn_fake_acp_daemon(listener, None);

    let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    runtime
        .handle_session_fork(JsonRpcMessage {
            id: Some(json!(1)),
            method: Some("session/fork".into()),
            params: json!({"sessionId": parent_id}),
        })
        .await
        .expect("fork should attach");

    let child_id = {
        let sessions = runtime.sessions.lock().await;
        assert_eq!(sessions.len(), 1, "fork should register one session");
        sessions.keys().next().expect("forked session").clone()
    };
    assert_ne!(child_id, parent_id);
    assert_eq!(child_id, FAKE_FORK_CHILD);

    runtime
        .handle_session_prompt(JsonRpcMessage {
            id: Some(json!(2)),
            method: Some("session/prompt".into()),
            params: json!({
                "sessionId": child_id,
                "prompt": [
                    {"type": "text", "text": "continue in the fork"},
                    {"type": "resource", "resource": {
                        "uri": "file:///demo.mp4", "mimeType": "video/mp4", "blob": "AAAAGGZ0eXBpc29tAAAAAGlzb21tcDQy"
                    }}
                ]
            }),
        })
        .await
        .expect("prompt should be accepted");

    let prompt = tokio::time::timeout(std::time::Duration::from_secs(2), prompt_rx)
        .await
        .expect("prompt should reach the forked connection")
        .expect("fake daemon should observe the prompt");
    assert_eq!(prompt["content"], "continue in the fork");
    assert_eq!(
        prompt["images"],
        json!([["video/mp4", "AAAAGGZ0eXBpc29tAAAAAGlzb21tcDQy"]])
    );
}

/// The fork reads its source over a connection of its own when the bridge has
/// not loaded that session. This one never answers the source's approvals, so
/// it must not leave the source with a host that is gone.
#[cfg(unix)]
#[tokio::test]
async fn a_fork_never_offers_to_answer_for_its_source() {
    let _guard = crate::storage::lock_test_env();
    let _home = AcpTestHome::new();
    let mut parent = crate::session::Session::create(None, None);
    parent.save_prepared().unwrap();
    let socket = crate::server::socket_path();
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    // Per session: what each attach and each later route said.
    let said = Arc::new(std::sync::Mutex::new(Vec::<(String, bool)>::new()));
    let heard = Arc::clone(&said);
    let daemon = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let heard = Arc::clone(&heard);
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut lines = BufReader::new(reader).lines();
                let mut session = String::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let request: Request = serde_json::from_str(&line).unwrap();
                    let id = request.id();
                    let reply = match request {
                        Request::Subscribe {
                            target_session_id,
                            routes_tool_approvals,
                            ..
                        } => {
                            session = target_session_id.unwrap_or_default();
                            let said = (session.clone(), routes_tool_approvals);
                            heard.lock().unwrap().push(said);
                            json!({"type":"done","id":id})
                        }
                        Request::SetToolApproval { enabled, .. } => {
                            heard.lock().unwrap().push((session.clone(), enabled));
                            json!({"type":"tool_approval_state","id":id,"planning_mode":false})
                        }
                        Request::GetModelCatalog { .. } => {
                            json!({"type":"history","id":id,"session_id":session,"messages":[]})
                        }
                        Request::Split { .. } => json!({"type":"split_response","id":id,
                            "new_session_id":FAKE_FORK_CHILD,"new_session_name":"child"}),
                        _ => json!({"type":"done","id":id}),
                    };
                    let reply = format!("{reply}\n");
                    if writer.write_all(reply.as_bytes()).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let extensions = vec![jcode_ext::BACKGROUND_TASKS.into()];
    runtime.jcode_ext.set(extensions).unwrap();
    let fork = JsonRpcMessage {
        id: Some(json!(1)),
        method: Some("session/fork".into()),
        params: json!({"sessionId": parent.id}),
    };
    runtime.handle_session_fork(fork).await.unwrap();
    daemon.abort();
    let said = said.lock().unwrap();
    let by = |id: &str| -> Vec<bool> {
        let of = said.iter().filter(|(session, _)| session == id);
        of.map(|(_, routes)| *routes).collect()
    };
    assert_eq!(by(&parent.id), [false, false], "the source");
    assert_eq!(by(FAKE_FORK_CHILD), [true, true], "the copy");
}

/// A2-2: the daemon may ask before the bridge has sent its route.
#[cfg(unix)]
#[tokio::test]
async fn an_attach_names_its_route_and_keeps_the_questions_that_come_first() {
    for (host, prompting) in [(false, false), (true, false), (false, true)] {
        let (client, server) = tokio::net::UnixStream::pair().unwrap();
        let daemon = tokio::spawn(async move {
            let (reader, mut writer) = server.into_split();
            let mut lines = BufReader::new(reader).lines();
            let mut routes = None;
            while let Some(line) = lines.next_line().await.unwrap() {
                let request: Request = serde_json::from_str(&line).unwrap();
                let id = request.id();
                let events = match request {
                    Request::Subscribe {
                        routes_tool_approvals,
                        ..
                    } => {
                        routes = Some(routes_tool_approvals);
                        vec![
                            json!({"type":"full_access_check","request_id":"full-access-1"}),
                            json!({"type":"tool_approval","request_id":"tool-approval-1",
                                "tool_call_id":"call-1","tool_name":"bash","input":{}}),
                        ]
                    }
                    Request::GetModelCatalog { .. } => {
                        vec![
                            json!({"type":"history","id":id,"session_id":"existing","messages":[]}),
                        ]
                    }
                    _ => vec![],
                };
                for event in events.into_iter().chain([json!({"type":"done","id":id})]) {
                    writer
                        .write_all(format!("{event}\n").as_bytes())
                        .await
                        .unwrap();
                }
            }
            routes.unwrap()
        });
        let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
        if host {
            let extensions = vec![jcode_ext::BACKGROUND_TASKS.into()];
            runtime.jcode_ext.set(extensions).unwrap();
        }
        let old = tokio::net::UnixStream::pair().unwrap().0.into_split();
        let old = DaemonSession::new("existing".into(), old.0, old.1, 1);
        old.prompt_running.store(prompting, Ordering::SeqCst);
        runtime
            .sessions
            .lock()
            .await
            .insert("existing".into(), Arc::new(old));
        let (reader, writer) = client.into_split();
        let session = runtime
            .attach_existing_session_connected(
                "existing".into(),
                PathBuf::from("/acp-test"),
                false,
                Default::default(),
                reader,
                writer,
            )
            .await
            .unwrap();
        for _ in 0..2 {
            let event =
                tokio::time::timeout(std::time::Duration::from_secs(5), session.read_event())
                    .await
                    .expect("the question was dropped")
                    .unwrap();
            let question = matches!(
                &event,
                ServerEvent::FullAccessCheck { .. } | ServerEvent::ToolApproval { .. }
            );
            assert!(question, "{event:?}");
        }
        drop(session);
        assert_eq!(daemon.await.unwrap(), host || prompting);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn fork_keeps_a_confirmed_route_missing_from_the_catalog() {
    let _guard = crate::storage::lock_test_env();
    for account in ["b", "a"] {
        let _home = AcpTestHome::new();
        let socket = crate::server::socket_path();
        std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let _rx = spawn_fake_acp_daemon(listener, Some(account));
        let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
        let source = runtime
            .attach_to_copy("source".into(), "/tmp".into())
            .await
            .unwrap();
        let route = serde_json::from_value(json!({
            "model":"claude-opus-5-6","provider":"Claude Code (b)",
            "api_method":"claude-code:b","available":true,"detail":""
        }))
        .unwrap();
        let expected = {
            let mut state = source.ui_state.lock().await;
            state.select_route(Some(crate::provider::RouteSelection::from_model_route(
                &route,
            )));
            state.current_model_id().unwrap()
        };
        runtime
            .sessions
            .lock()
            .await
            .insert("source".into(), Arc::new(source));
        runtime
            .handle_session_fork(JsonRpcMessage {
                id: Some(json!(1)),
                method: Some("session/fork".into()),
                params: json!({"sessionId":"source"}),
            })
            .await
            .unwrap();
        let sessions = runtime.sessions.lock().await;
        let child = sessions[FAKE_FORK_CHILD].ui_state.lock().await;
        let mut response = json!({});
        insert_session_configuration(&mut response, &child);
        if account == "b" {
            assert_eq!(response["models"]["currentModelId"], expected);
            assert_eq!(response["configOptions"][0]["currentValue"], expected);
        } else {
            assert_ne!(child.current_model_id().unwrap(), expected);
            assert_eq!(child.claude_code_method.as_deref(), Some("claude-code:a"));
        }
    }
}
