//! Purpose: Exercise concurrent ACP control and cancellation dispatch.
//! Invariants: Requests are serialized on private fixture streams without a live daemon.
//! Outbound module/file tree:
//! src/cli/acp/control_dispatch_tests.rs
//! ├── crates/jcode-base/src/transport/mod.rs
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! ├── external: tokio [test]
//! ├── src/cli/acp.rs
//! └── src/cli/acp/control.rs
use super::*;

#[tokio::test]
async fn auth_never_again_t3_open_model_effort_mode_then_prompt() {
    for (model, provider, api_method) in [
        ("gpt-6[web]", "OpenAI", "chatgpt-web"),
        ("claude-opus-5-5", "Claude Code", "claude-code:test-account"),
    ] {
        for (resume, terminal) in [
            (false, "done"),
            (true, "done"),
            (true, "error"),
            (true, "cancelled"),
        ] {
            let (client, daemon) = crate::transport::stream_pair().unwrap();
            let (reader, writer) = client.into_split();
            let mut runtime =
                AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Auto, None, None);
            // A host can read a reply while the following notification is blocked.
            let (output, capture) = tokio::io::duplex(1);
            runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
            let route: crate::provider::ModelRoute = serde_json::from_value(json!({
                "model":model, "provider":provider, "api_method":api_method,
                "available":true, "detail":""
            }))
            .unwrap();
            let saved = SessionUiState {
                available_model_routes: vec![route.clone()],
                ..Default::default()
            }
            .model_choices()[0]
                .0
                .clone();
            let peer = tokio::spawn(async move {
                let (read, mut write) = daemon.into_split();
                let mut read = BufReader::new(read);
                let mut line = String::new();
                let mut selected = false;
                loop {
                    line.clear();
                    if read.read_line(&mut line).await.unwrap() == 0 {
                        break;
                    }
                    let request: Request = serde_json::from_str(&line).unwrap();
                    let history = |id| {
                        json!({"type":"history", "id":id,
                    "session_id":"fixture", "messages":[], "provider_name":"OpenAI",
                    "provider_model":"gpt-6.1-sol", "available_models":["gpt-6.1-sol"],
                    "available_model_routes":[route]})
                    };
                    let event = match request {
                        Request::Subscribe {
                            id,
                            target_session_id,
                            ..
                        } => {
                            assert_eq!(target_session_id.as_deref(), resume.then_some("fixture"));
                            if resume {
                                write
                                    .write_all(format!("{}\n", history(id)).as_bytes())
                                    .await
                                    .unwrap();
                            }
                            json!({"type":"done", "id":id})
                        }
                        Request::GetHistory { id } | Request::GetModelCatalog { id, .. } => {
                            history(id)
                        }
                        Request::SetSessionEnv { id, .. } => json!({"type":"done", "id":id}),
                        Request::SetRoute { id, selection, .. } => {
                            assert_eq!(selection.model, model);
                            assert_eq!(selection.api_method, api_method);
                            selected = true;
                            json!({"type":"model_changed", "id":id, "model":selection.model,
                            "provider_name":provider, "error":null})
                        }
                        Request::SetReasoningEffort { id, effort, .. } => {
                            assert!(selected, "T3 must apply its saved route before effort");
                            json!({"type":"reasoning_effort_changed", "id":id,
                            "effort":effort, "model":model, "error":null})
                        }
                        Request::SetPlanningMode { id, .. } => json!({"type":"done", "id":id}),
                        Request::SetToolApproval { id, enabled, .. } => {
                            if !enabled {
                                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                            }
                            json!({"type":"tool_approval_state",
                        "id":id, "enabled":enabled, "planning_mode":false})
                        }
                        Request::Message { id, .. } => {
                            assert!(selected, "prompt must use the restored route");
                            if terminal == "error" {
                                json!({"type":"error", "id":id, "message":"provider temporarily unavailable"})
                            } else {
                                if terminal == "cancelled" {
                                    write
                                        .write_all(
                                            format!(
                                                "{}\n{}\n",
                                                json!({"type":"ack", "id":id}),
                                                json!({"type":"interrupted"})
                                            )
                                            .as_bytes(),
                                        )
                                        .await
                                        .unwrap();
                                }
                                json!({"type":"done", "id":id})
                            }
                        }
                        other => panic!("unexpected lifecycle request {other:?}"),
                    };
                    write
                        .write_all(format!("{event}\n").as_bytes())
                        .await
                        .unwrap();
                }
            });
            let cwd = PathBuf::from("/acp-test");
            let session = if resume {
                runtime
                    .attach_existing_session_connected(
                        "fixture".into(),
                        cwd,
                        false,
                        Default::default(),
                        reader,
                        writer,
                    )
                    .await
                    .unwrap()
            } else {
                runtime
                    .create_new_session_connected(cwd, Default::default(), reader, writer)
                    .await
                    .unwrap()
            };
            let session = Arc::new(session);
            runtime
                .sessions
                .lock()
                .await
                .insert("fixture".into(), session.clone());
            let mut capture = BufReader::new(capture);
            let steps = [
                (
                    "session/set_config_option",
                    json!({"configId":"model", "value":saved}),
                ),
                (
                    "session/set_config_option",
                    json!({"configId":"reasoning_effort", "value":"high"}),
                ),
                ("session/set_mode", json!({"modeId":"default"})),
                (
                    "session/prompt",
                    json!({"prompt":[{"type":"text", "text":"fixture"}]}),
                ),
                (
                    "session/set_config_option",
                    json!({"configId":"reasoning_effort", "value":"low"}),
                ),
                (
                    "session/prompt",
                    json!({"prompt":[{"type":"text", "text":"next fixture"}]}),
                ),
            ];
            for (index, (method, mut params)) in steps.into_iter().enumerate() {
                let id = index + 10;
                params["sessionId"] = json!("fixture");
                runtime
                    .handle_message(JsonRpcMessage {
                        id: Some(json!(id)),
                        method: Some(method.into()),
                        params,
                    })
                    .await
                    .unwrap();
                // Let the next request run before draining the previous notification.
                tokio::task::yield_now().await;
                tokio::time::timeout(std::time::Duration::from_secs(2), async {
                    loop {
                        let mut line = String::new();
                        capture.read_line(&mut line).await.unwrap();
                        let reply: Value = serde_json::from_str(&line).unwrap();
                        if reply["id"] == id {
                            if method == "session/prompt" && terminal == "error" {
                                assert_eq!(reply["error"]["code"], -32603, "{reply}");
                                assert_eq!(
                                    reply["error"]["message"],
                                    "provider temporarily unavailable"
                                );
                            } else {
                                assert!(
                                    reply.get("error").is_none(),
                                    "{method} after resume={resume}: {reply}"
                                );
                                if method == "session/prompt" {
                                    assert_eq!(
                                        reply["result"]["stopReason"],
                                        if terminal == "cancelled" {
                                            "cancelled"
                                        } else {
                                            "end_turn"
                                        }
                                    );
                                }
                            }
                            assert!(
                                !session.prompt_running.load(Ordering::SeqCst),
                                "reply preceded admission cleanup"
                            );
                            break;
                        }
                    }
                })
                .await
                .expect("T3 lifecycle reply timed out");
            }
            runtime.sessions.lock().await.clear();
            drop(session);
            peer.abort();
        }
    }
}

#[tokio::test]
async fn auth_never_again_busy_is_not_auth_required() {
    let (client, _daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("fixture".into(), reader, writer, 1));
    session.prompt_running.store(true, Ordering::SeqCst);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Auto, None, None);
    let (output, capture) = tokio::io::duplex(4096);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session);
    runtime
        .handle_set_config_option(JsonRpcMessage {
            id: Some(json!(1)),
            method: Some("session/set_config_option".into()),
            params: json!({"sessionId":"fixture", "configId":"reasoning_effort", "value":"high"}),
        })
        .await
        .unwrap();
    // Explicit protocol auth errors must still keep their reserved code.
    runtime
        .write_error_value(json!(2), -32000, "Authentication required".into())
        .await
        .unwrap();
    let mut capture = BufReader::new(capture);
    for (id, code) in [(1, -32603), (2, -32000)] {
        let mut line = String::new();
        capture.read_line(&mut line).await.unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], id);
        assert_eq!(reply["error"]["code"], code);
        if id == 1 {
            assert!(
                reply["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("processing a prompt")
            );
        }
    }
}

#[tokio::test]
async fn auth_never_again_prompt_reply_waits_for_permission_cleanup() {
    for terminal in ["done", "error", "cancelled"] {
        let (client, daemon) = crate::transport::stream_pair().unwrap();
        let (reader, writer) = client.into_split();
        let session = Arc::new(DaemonSession::new("fixture".into(), reader, writer, 1));
        let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Auto, None, None);
        let (output, capture) = tokio::io::duplex(4096);
        runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
        runtime
            .sessions
            .lock()
            .await
            .insert("fixture".into(), session.clone());
        runtime.handle_session_prompt(JsonRpcMessage {
            id: Some(json!(7)), method: Some("session/prompt".into()),
            params: json!({"sessionId":"fixture", "prompt":[{"type":"text", "text":"fixture"}]}),
        }).await.unwrap();
        let (reader, mut writer) = daemon.into_split();
        let mut reader = BufReader::new(reader);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert!(matches!(
            serde_json::from_str::<Request>(&line).unwrap(),
            Request::SetToolApproval { enabled: true, .. }
        ));
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let Request::Message { id, .. } = serde_json::from_str(&line).unwrap() else {
            panic!("{line}")
        };
        // Hold the cleanup write after the turn ends, as a congested daemon can.
        let blocked = session.writer.lock().await;
        if terminal == "cancelled" {
            writer
                .write_all(
                    format!(
                        "{}\n{}\n",
                        json!({"type":"ack", "id":id}),
                        json!({"type":"interrupted"})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
        let event = if terminal == "error" {
            json!({"type":"error", "id":id, "message":"provider temporarily unavailable"})
        } else {
            json!({"type":"done", "id":id})
        };
        writer
            .write_all(format!("{event}\n").as_bytes())
            .await
            .unwrap();
        let mut capture = BufReader::new(capture);
        line.clear();
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(25),
                capture.read_line(&mut line)
            )
            .await
            .is_err(),
            "reply escaped cleanup: {line}"
        );
        assert!(session.prompt_running.load(Ordering::SeqCst));
        drop(blocked);
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        assert!(matches!(
            serde_json::from_str::<Request>(&line).unwrap(),
            Request::SetToolApproval { enabled: false, .. }
        ));
        line.clear();
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            capture.read_line(&mut line),
        )
        .await
        .unwrap()
        .unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], 7);
        assert!(!session.prompt_running.load(Ordering::SeqCst));
    }
}

#[tokio::test]
async fn configuration_dispatch_keeps_input_available_for_cancel() {
    let (client, peer) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("fixture".into(), reader, writer, 1));
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, capture) = tokio::io::duplex(65536);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session.clone());
    runtime.handle_message(JsonRpcMessage::parse(r#"{"jsonrpc":"2.0","id":1,"method":"session/set_reasoning_effort","params":{"sessionId":"fixture","effort":"high"}}"#).unwrap()).await.unwrap();
    let (read, _write) = peer.into_split();
    let mut read = BufReader::new(read);
    let mut line = String::new();
    read.read_line(&mut line).await.unwrap();
    assert!(matches!(
        serde_json::from_str::<Request>(&line).unwrap(),
        Request::SetReasoningEffort { .. }
    ));
    runtime
        .handle_message(
            JsonRpcMessage::parse(
                r#"{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"fixture"}}"#,
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let mut capture = BufReader::new(capture);
    line.clear();
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        capture.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(reply["id"], 1);
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("cancelled")
    );
    assert!(!session.prompt_running.load(Ordering::SeqCst));
}

#[tokio::test]
async fn cancel_immediately_after_prompt_dispatch_is_not_reset_by_spawned_task() {
    let (client, _peer) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("fixture".into(), reader, writer, 1));
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, capture) = tokio::io::duplex(65536);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session.clone());
    runtime.handle_session_prompt(JsonRpcMessage::parse(r#"{"jsonrpc":"2.0","id":1,"method":"session/prompt","params":{"sessionId":"fixture","prompt":[{"type":"text","text":"/models"}]}}"#).unwrap()).await.unwrap();
    runtime
        .handle_session_cancel(JsonRpcMessage {
            id: None,
            method: Some("session/cancel".into()),
            params: json!({"sessionId":"fixture"}),
        })
        .await
        .unwrap();
    let mut capture = BufReader::new(capture);
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        capture.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["result"]["stopReason"],
        "cancelled"
    );
    assert!(!session.prompt_running.load(Ordering::SeqCst));
}
