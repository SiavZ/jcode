// Purpose: Test that resume restores the model, history and interrupted state of a session.
// Invariants: Reload-interrupted sessions must be reported as interrupted so that clients continue them.
// Outbound module/file tree:
// tests/e2e/provider_behavior/session_resume.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// └── tests/e2e/test_support/mod.rs
use crate::test_support::*;

/// Test that resume restores model selection and tool output in history
#[tokio::test]
async fn test_resume_restores_model_and_tool_history() -> Result<()> {
    let _env = setup_test_env()?;
    let runtime_dir = short_runtime_dir(format!(
        "jcode-resume-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&runtime_dir)?;

    let mut session = Session::create(None, Some("Resume Test".to_string()));
    session.model = Some("gpt-5.2-codex".to_string());
    session.add_message(
        jcode::message::Role::User,
        vec![jcode::message::ContentBlock::Text {
            text: "Run a tool".to_string(),
            cache_control: None,
        }],
    );
    session.add_message(
        jcode::message::Role::Assistant,
        vec![
            jcode::message::ContentBlock::Text {
                text: "Running...".to_string(),
                cache_control: None,
            },
            jcode::message::ContentBlock::ToolUse {
                id: "tool-1".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({"cmd": "echo hi"}),
                thought_signature: None,
            },
        ],
    );
    session.add_message(
        jcode::message::Role::User,
        vec![jcode::message::ContentBlock::ToolResult {
            tool_use_id: "tool-1".to_string(),
            content: "hi\n".to_string(),
            is_error: None,
        }],
    );
    session.save()?;

    let socket_path = runtime_dir.join("jcode.sock");
    let debug_socket_path = runtime_dir.join("jcode-debug.sock");

    // Default model = claude, resume should switch to gpt-5.2-codex
    let provider = MockProvider::with_models(vec!["claude-opus-4-5-20251101", "gpt-5.2-codex"]);
    let provider: Arc<dyn jcode::provider::Provider> = Arc::new(provider);
    let server_instance =
        server::Server::new_with_paths(provider, socket_path.clone(), debug_socket_path.clone());
    let server_handle = tokio::spawn(async move { server_instance.run().await });

    let mut client = wait_for_subscribed_server_client(&socket_path).await?;
    let resume_id = client.resume_session(&session.id).await?;

    let mut history_event = None;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let event = tokio::time::timeout(Duration::from_secs(1), client.read_event()).await??;
        match event {
            ServerEvent::History {
                id,
                messages,
                provider_model,
                ..
            } if id == resume_id => {
                history_event = Some((messages, provider_model));
                break;
            }
            _ => {}
        }
    }

    abort_server_and_cleanup(&server_handle, &socket_path, &debug_socket_path);

    let (messages, provider_model) =
        history_event.ok_or_else(|| anyhow::anyhow!("Did not receive history event"))?;

    assert_eq!(provider_model, Some("gpt-5.2-codex".to_string()));

    let tool_msg = messages
        .iter()
        .find(|m| m.role == "tool")
        .ok_or_else(|| anyhow::anyhow!("Tool message missing in history"))?;
    assert!(tool_msg.content.contains("hi"));
    let tool_data = tool_msg
        .tool_data
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Tool metadata missing in history"))?;
    assert_eq!(tool_data.name, "bash");

    Ok(())
}

/// Test that resuming a session the client already shows returns its stored
/// messages and keeps the provider session id for the next turn
#[tokio::test]
async fn test_resume_session_with_local_history_uses_metadata_only_history() -> Result<()> {
    let _env = setup_test_env()?;
    let runtime_dir = short_runtime_dir(format!(
        "jcode-target-subscribe-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&runtime_dir)?;

    let mut session = Session::create(None, Some("Target Subscribe Test".to_string()));
    session.model = Some("model-a".to_string());
    session.provider_session_id = Some("provider-resume-123".to_string());
    session.add_message(
        jcode::message::Role::User,
        vec![jcode::message::ContentBlock::Text {
            text: "Existing local history".to_string(),
            cache_control: None,
        }],
    );
    session.add_message(
        jcode::message::Role::Assistant,
        vec![jcode::message::ContentBlock::Text {
            text: "Existing assistant response".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    let socket_path = runtime_dir.join("jcode.sock");
    let debug_socket_path = runtime_dir.join("jcode-debug.sock");

    let provider = Arc::new(MockProvider::with_models(vec!["model-a"]));
    provider.queue_response(vec![
        StreamEvent::TextDelta("resumed ok".to_string()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
    ]);

    let provider_dyn: Arc<dyn jcode::provider::Provider> = provider.clone();
    let server_instance = server::Server::new_with_paths(
        provider_dyn,
        socket_path.clone(),
        debug_socket_path.clone(),
    );
    let server_handle = tokio::spawn(async move { server_instance.run().await });

    let mut client = wait_for_server_client(&socket_path).await?;
    let subscribe_id = client.subscribe().await?;

    let mut saw_done = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let event = tokio::time::timeout(Duration::from_secs(1), client.read_event()).await??;
        match event {
            ServerEvent::Done { id } if id == subscribe_id => {
                saw_done = true;
                break;
            }
            _ => {}
        }
    }

    assert!(saw_done, "Did not receive subscribe done event");

    let resume_id = client
        .resume_session_with_options(&session.id, true, false)
        .await?;
    let mut history_checked = false;
    let mut resume_done = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !(history_checked && resume_done) {
        let event = tokio::time::timeout(Duration::from_secs(1), client.read_event()).await??;
        match event {
            ServerEvent::Ack { .. } => continue,
            ServerEvent::History {
                id,
                session_id,
                messages,
                provider_model,
                ..
            } if id == resume_id => {
                assert_eq!(session_id, session.id);
                assert_eq!(
                    messages.len(),
                    2,
                    "resume history should include persisted local messages"
                );
                assert_eq!(messages[0].role, "user");
                assert!(messages[0].content.contains("Existing local history"));
                assert_eq!(messages[1].role, "assistant");
                assert!(
                    messages[1].content.contains("Existing assistant response"),
                    "resume history should include persisted assistant response"
                );
                assert_eq!(provider_model, Some("model-a".to_string()));
                history_checked = true;
            }
            ServerEvent::Done { id } if id == resume_id => {
                resume_done = true;
            }
            ServerEvent::Error { id, message, .. } if id == resume_id => {
                anyhow::bail!("resume_session failed: {}", message);
            }
            _ => {}
        }
    }

    assert!(history_checked, "Did not receive resume history event");
    assert!(resume_done, "Did not receive resume done event");

    let msg_id = client.send_message("continue resumed session").await?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_message_done = false;
    let mut seen_events = Vec::new();
    while Instant::now() < deadline {
        let event = tokio::time::timeout(Duration::from_secs(1), client.read_event()).await??;
        seen_events.push(format!("{event:?}"));
        if matches!(event, ServerEvent::Done { id } if id == msg_id) {
            saw_message_done = true;
            break;
        }
    }
    assert!(
        saw_message_done,
        "Did not receive Done for resumed message. Seen events: {}\nstate={}\nhistory={}\nlogs={}",
        seen_events.join(" | "),
        debug_run_command(debug_socket_path.clone(), "state", Some(&session.id))
            .await
            .unwrap_or_else(|err| format!("<state error: {err}>")),
        debug_run_command(debug_socket_path.clone(), "history", Some(&session.id))
            .await
            .unwrap_or_else(|err| format!("<history error: {err}>")),
        jcode_env::var_os("JCODE_HOME")
            .and_then(|home| latest_log_excerpt(std::path::Path::new(&home)))
            .unwrap_or_else(|| "<no logs>".to_string())
    );

    let resume_ids = provider.captured_resume_session_ids.lock().unwrap().clone();
    assert_eq!(
        resume_ids.last().cloned(),
        Some(Some("provider-resume-123".to_string()))
    );

    abort_server_and_cleanup(&server_handle, &socket_path, &debug_socket_path);

    Ok(())
}

/// End-to-end: resume_all_sessions continues a live session whose last
/// visible turn is an unanswered (interrupted) user message, and reports a
/// summary describing the resumed session.
#[tokio::test]
async fn test_resume_all_sessions_continues_interrupted_live_session() -> Result<()> {
    let _env = setup_test_env()?;
    let runtime_dir = short_runtime_dir(format!(
        "jcode-resume-all-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&runtime_dir)?;

    // A session left with a pending user turn the assistant never answered.
    let mut session = Session::create(None, Some("Interrupted Session".to_string()));
    session.model = Some("model-a".to_string());
    session.add_message(
        jcode::message::Role::User,
        vec![jcode::message::ContentBlock::Text {
            text: "keep going on the migration".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    let socket_path = runtime_dir.join("jcode.sock");
    let debug_socket_path = runtime_dir.join("jcode-debug.sock");

    let provider = MockProvider::with_models(vec!["model-a"]);
    provider.queue_response(vec![
        StreamEvent::TextDelta("Continuing the migration now.".to_string()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
    ]);
    let provider: Arc<dyn jcode::provider::Provider> = Arc::new(provider);
    let server_instance =
        server::Server::new_with_paths(provider, socket_path.clone(), debug_socket_path.clone());
    let server_handle = tokio::spawn(async move { server_instance.run().await });

    let mut client = wait_for_server_client(&socket_path).await?;
    let subscribe_id = client.subscribe().await?;
    let _ = collect_until_done_unix(&mut client, subscribe_id).await?;

    // Make the interrupted session live by attaching this client to it.
    let resume_id = client.resume_session(&session.id).await?;
    let _ = collect_until_done_unix(&mut client, resume_id).await?;

    // Ask the server to continue every interrupted live session.
    let resume_all_id = client.resume_all_sessions().await?;

    let mut saw_continuation = false;
    let mut resume_all_result: Option<(usize, usize)> = None;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && (!saw_continuation || resume_all_result.is_none()) {
        let event = tokio::time::timeout(Duration::from_secs(2), client.read_event()).await??;
        match event {
            ServerEvent::TextDelta { text } if text.contains("Continuing the migration now.") => {
                saw_continuation = true;
            }
            ServerEvent::ResumeAllResult {
                id,
                resumed,
                skipped,
                ..
            } if id == resume_all_id => {
                resume_all_result = Some((resumed, skipped));
            }
            _ => {}
        }
    }

    abort_server_and_cleanup(&server_handle, &socket_path, &debug_socket_path);

    assert!(
        saw_continuation,
        "interrupted live session should stream a continuation after resume_all_sessions"
    );
    let (resumed, skipped) =
        resume_all_result.ok_or_else(|| anyhow::anyhow!("did not receive ResumeAllResult"))?;
    assert_eq!(resumed, 1, "exactly one interrupted session should resume");
    assert_eq!(skipped, 0, "no live session should be skipped");

    Ok(())
}

#[tokio::test]
async fn test_resume_session_reports_reload_interruption_for_peer_sessions() -> Result<()> {
    let _env = setup_test_env()?;
    let runtime_dir = short_runtime_dir(format!(
        "jcode-reload-interruption-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&runtime_dir)?;

    let mut session = Session::create(None, Some("Reload Interrupted Session".to_string()));
    session.model = Some("model-a".to_string());
    session.add_message(
        jcode::message::Role::User,
        vec![jcode::message::ContentBlock::ToolResult {
            tool_use_id: "tool_bash_1".to_string(),
            content: "[Tool 'bash' interrupted by server reload after 0.2s]".to_string(),
            is_error: Some(true),
        }],
    );
    session.save()?;

    let socket_path = runtime_dir.join("jcode.sock");
    let debug_socket_path = runtime_dir.join("jcode-debug.sock");

    let provider = Arc::new(MockProvider::with_models(vec!["model-a"]));
    let provider_dyn: Arc<dyn jcode::provider::Provider> = provider.clone();
    let server_instance = server::Server::new_with_paths(
        provider_dyn,
        socket_path.clone(),
        debug_socket_path.clone(),
    );
    let server_handle = tokio::spawn(async move { server_instance.run().await });

    let mut client = wait_for_server_client(&socket_path).await?;
    let subscribe_id = client.subscribe().await?;
    let subscribe_events = collect_until_done_unix(&mut client, subscribe_id).await?;
    assert!(
        subscribe_events
            .iter()
            .any(|event| matches!(event, ServerEvent::Done { id } if *id == subscribe_id)),
        "expected subscribe to finish, got: {subscribe_events:?}"
    );

    let resume_id = client.resume_session(&session.id).await?;
    let events = collect_until_done_unix(&mut client, resume_id).await?;

    let history_event = events
        .iter()
        .find_map(|event| match event {
            ServerEvent::History {
                id,
                session_id,
                was_interrupted,
                ..
            } if *id == resume_id => Some((session_id.clone(), *was_interrupted)),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("Did not receive resume history event: {events:?}"))?;

    assert_eq!(history_event.0, session.id);
    assert_eq!(
        history_event.1,
        Some(true),
        "reload-interrupted peer sessions should be marked interrupted so clients auto-continue"
    );

    abort_server_and_cleanup(&server_handle, &socket_path, &debug_socket_path);

    Ok(())
}
