// Purpose: Check bounded follow-up turns, observer opt-out and terminal error handling with scripted provider responses.
// Invariants: Stop at the applicable retry bound and deliver one terminal outcome in the same transcript.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/continuations.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn ordinary_socket_auto_poke_stops_at_the_retry_budget_and_has_one_final_done() {
    continuation_socket_workflow(false, true).await;
}

#[tokio::test]
async fn ordinary_socket_stops_before_a_third_tool_free_poke_and_has_one_final_done() {
    continuation_socket_workflow(false, false).await;
}

#[tokio::test]
async fn second_socket_can_disable_auto_poke_during_a_continuation() {
    continuation_socket_workflow(true, false).await;
}

const POLICY_ERROR: &str = "invalid_request (cyber_policy): first request flagged";

#[tokio::test]
async fn cyber_policy_continues_once_without_todos_in_the_same_history() {
    policy_socket_workflow(&[POLICY_ERROR], false, 2).await;
}

#[tokio::test]
async fn repeated_cyber_policy_returns_only_the_second_error() {
    const REPEAT: &str = "invalid_request (cyber_policy): continuation flagged";
    policy_socket_workflow(&[POLICY_ERROR, REPEAT], false, 2).await;
}

#[tokio::test]
async fn poke_off_leaves_cyber_policy_terminal() {
    policy_socket_workflow(&[POLICY_ERROR], true, 1).await;
}

#[tokio::test]
async fn unrelated_invalid_request_does_not_trigger_a_policy_poke() {
    const INVALID: &str = "invalid_request (invalid_parameter): unknown parameter";
    policy_socket_workflow(&[INVALID], false, 1).await;
}

async fn policy_socket_workflow(
    failures: &'static [&'static str],
    disable_poke: bool,
    expected_calls: usize,
) {
    const PROMPT: &str = "Summarize the release notes";
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider {
        failures,
        ..Default::default()
    };
    let sessions = Arc::new(crate::server::SessionManager::new());
    let (task, mut reader, mut writer) = daemon_connections(provider.clone(), sessions)();
    send(
        &mut writer,
        json!({"type":"subscribe","id":1,"working_dir":home._home.path()}),
    )
    .await;
    let session_id = receive_session_id(&mut reader).await;
    if disable_poke {
        disable_auto_poke(&mut reader, &mut writer).await;
    }
    send(
        &mut writer,
        json!({"type":"message","id":2,"content":PROMPT}),
    )
    .await;

    let mut reminder = None;
    let mut reply = String::new();
    let error = loop {
        match receive(&mut reader).await {
            ServerEvent::SoftInterruptInjected {
                content,
                display_role,
                ..
            } if content.starts_with("[auto]") => {
                assert_eq!(display_role.as_deref(), Some("system"));
                assert!(content.contains("cyber_policy"));
                assert!(content.contains("Keep going only with permitted work"));
                assert!(reminder.replace(content).is_none(), "duplicate reminder");
            }
            ServerEvent::TextDelta { text } => reply.push_str(&text),
            ServerEvent::Done { id: 2 } => break None,
            ServerEvent::Error { id: 2, message, .. } => break Some(message),
            ServerEvent::Error { message, .. } => panic!("unexpected error: {message}"),
            _ => {}
        }
    };
    match failures.get(expected_calls - 1) {
        Some(&expected) => assert!(
            error.as_deref().is_some_and(|e| e.contains(expected)),
            "{error:?}"
        ),
        None => {
            assert_eq!(error, None);
            assert_eq!(reply, "model turn 2");
        }
    }

    let history = history_after_terminal(&mut reader, &mut writer).await;
    assert_eq!(provider.calls.load(Ordering::SeqCst), expected_calls);
    assert_eq!(reminder.is_some(), expected_calls == 2);
    let mut expected = vec![("user", PROMPT)];
    if let Some(reminder) = reminder.as_deref() {
        let input = provider.recovery_input.get().unwrap();
        assert_eq!(input.matches(PROMPT).count(), 1);
        assert_eq!(input.matches(reminder).count(), 1);
        assert!(input.find(PROMPT) < input.find(reminder));
        expected.push(("system", reminder));
    }
    let inputs = history
        .iter()
        .filter(|m| m.role == "user" || m.content.starts_with("[auto]"))
        .map(|m| (m.role.as_str(), m.content.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(inputs, expected);
    let saved = crate::session::Session::load(&session_id).unwrap();
    let persisted = crate::session::render_messages(&saved);
    let inputs = persisted
        .iter()
        .filter(|m| m.role == "user" || m.content.starts_with("[auto]"))
        .map(|m| (m.role.as_str(), m.content.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(inputs, expected);
    drop((reader, writer));
    task.await.unwrap().unwrap();
}

async fn continuation_socket_workflow(disable_from_observer: bool, productive: bool) {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider {
        productive,
        ..Default::default()
    };
    let sessions: SessionAgents = Arc::new(crate::server::SessionManager::new());
    let connect = daemon_connections(provider.clone(), sessions.clone());
    let (task, mut reader, mut writer) = connect();
    // Deliberately omit supports_runtime_continuation and all special capabilities.
    send(
        &mut writer,
        json!({"type":"subscribe","id":1,"working_dir":home._home.path()}),
    )
    .await;
    while !matches!(receive(&mut reader).await, ServerEvent::Done { id: 1 }) {}
    let session_id = sessions.read().await.keys().next().unwrap().clone();
    provider.session.set(session_id.clone()).unwrap();
    let mut observer = if disable_from_observer {
        let (task, mut reader, mut writer) = connect();
        send(&mut writer, json!({"type":"subscribe","id":10,"target_session_id":session_id,"working_dir":home._home.path()})).await;
        while !matches!(receive(&mut reader).await, ServerEvent::Done { id: 10 }) {}
        Some((task, reader, writer))
    } else {
        None
    };
    crate::todo::save_todos(
        &session_id,
        &[crate::todo::TodoItem {
            id: "unfinished".into(),
            content: "Finish the ordinary client task".into(),
            status: "pending".into(),
            priority: "high".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    send(
        &mut writer,
        json!({"type":"message","id":2,"content":"work on the pending task"}),
    )
    .await;
    tokio::time::timeout(
        Duration::from_secs(10),
        provider.continuation_started.notified(),
    )
    .await
    .expect("ordinary client did not get daemon-owned continuation");
    // Drain the real wire while the second model request is held open. A Done
    // from the initial turn would be a premature terminal, even if more follows.
    let mut saw_notice = false;
    let before_release = tokio::time::timeout(Duration::from_millis(150), async {
        loop {
            let event = receive(&mut reader).await;
            if let ServerEvent::Notification { message, .. } = &event {
                // The fork's notice carries the retry countdown ("Auto-poke 1/3: 2 left").
                saw_notice |= message.contains("/poke off");
            }
            assert!(
                !matches!(event, ServerEvent::Done { id: 2 }),
                "premature Done: {event:?}"
            );
            assert!(
                !matches!(event, ServerEvent::Error { .. }),
                "unexpected error: {event:?}"
            );
        }
    })
    .await;
    assert!(before_release.is_err());
    assert!(saw_notice, "missing continuation notice on the socket");

    if let Some((_, observer_reader, observer_writer)) = observer.as_mut() {
        disable_auto_poke(observer_reader, observer_writer).await;
    }
    provider.release_continuation.notify_one();
    let mut saw_off_notice = false;
    let mut stops = 0;
    loop {
        let event = receive(&mut reader).await;
        assert!(
            !matches!(event, ServerEvent::Error { .. }),
            "unexpected error: {event:?}"
        );
        if let ServerEvent::Notification { message, .. } = &event {
            saw_off_notice |= message.contains("Auto-poke skipped: auto-poke is off");
            stops += usize::from(message == crate::todo::TOOL_FREE_POKE_NOTICE);
        }
        if matches!(event, ServerEvent::Done { id: 2 }) {
            break;
        }
    }
    assert_eq!(saw_off_notice, disable_from_observer);
    assert_eq!(stops, usize::from(!disable_from_observer && !productive));
    let expected = if disable_from_observer {
        2
    } else if productive {
        // Tool calls do not change the todos, so the fork's retry budget caps the pokes.
        1 + usize::from(crate::todo::followup::INCOMPLETE_TODO_MAX_ATTEMPTS)
    } else {
        1 + 2
    };
    assert_eq!(provider.calls.load(Ordering::SeqCst), expected);
    history_after_terminal(&mut reader, &mut writer).await;
    assert_eq!(provider.calls.load(Ordering::SeqCst), expected);
    task.abort();
    let _ = task.await;
    if let Some((task, _, _)) = observer {
        task.abort();
        let _ = task.await;
    }
}

/// SIGTERM cut an attached client's turn whose saved transcript already ended
/// in a finished assistant round, as the Claude Code provider saves it. The
/// next daemon lets that client continue once, and only once.
#[test]
fn sigterm_cut_turn_with_a_settled_tail_continues_once_after_reattach() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let _test = jcode_env::EnvVarGuard::set("JCODE_TEST_SESSION", "1");
    let _tmp = jcode_env::EnvVarGuard::set("TMPDIR", home._runtime.path());
    let daemon = || tokio::runtime::Runtime::new().unwrap();
    let provider = ContinuationProvider::default();
    let continuation =
        crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message();

    let dying = daemon();
    let (sid, client) = dying.block_on(async {
        let members = Arc::new(RwLock::new(HashMap::new()));
        let (_task, mut reader, mut writer) = daemon_connections_with_state(
            provider.clone(),
            SessionAgents::default(),
            Default::default(),
            members.clone(),
        )();
        send(
            &mut writer,
            json!({"type":"subscribe", "id":1, "working_dir":home._home.path()}),
        )
        .await;
        let sid = receive_session_id(&mut reader).await;
        send(
            &mut writer,
            json!({"type":"message", "id":2, "content":"first prompt"}),
        )
        .await;
        while !matches!(receive(&mut reader).await, ServerEvent::Done { id: 2 }) {}
        history_after_terminal(&mut reader, &mut writer).await;
        let recorded =
            crate::server::reload_recovery::shutdown::persist_shutdown_intents(members.read().await.values());
        assert_eq!(recorded, 0, "a completed turn owes no continuation");

        send(
            &mut writer,
            json!({"type":"message", "id":4, "content":"second prompt"}),
        )
        .await;
        provider.continuation_started.notified().await;
        // What the SIGTERM handler runs after the save drain.
        crate::server::reload_recovery::shutdown::persist_shutdown_intents(members.read().await.values());
        (sid, (reader, writer))
    });
    // The daemon dies with the turn in flight: nothing finishes it.
    dying.shutdown_timeout(Duration::from_secs(10));
    drop(client);
    assert!(!crate::turn_cancel_registry::has_active_turn(&sid));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);

    let mut saved = crate::session::Session::load(&sid).unwrap();
    saved.add_message(
        crate::message::Role::Assistant,
        vec![ContentBlock::Text {
            text: "round saved before the exit".into(),
            cache_control: None,
        }],
    );
    saved.mark_active_unregistered();
    saved.save().unwrap();

    daemon().block_on(async {
        let connect = daemon_connections(provider.clone(), SessionAgents::default());
        let history = |id: u64| json!({"type":"get_history", "id":id});
        let (task, mut reader, mut writer) = connect();
        send(
            &mut writer,
            json!({"type":"subscribe", "id":5, "target_session_id":sid}),
        )
        .await;
        assert_eq!(receive_session_id(&mut reader).await, sid);
        send(&mut writer, history(6)).await;
        let (was_interrupted, recovery) = loop {
            if let ServerEvent::History {
                id: 6,
                was_interrupted,
                reload_recovery,
                activity,
                ..
            } = receive(&mut reader).await
            {
                // A client ignores the directive of a session that is still busy.
                assert!(!activity.is_some_and(|activity| activity.is_processing));
                break (was_interrupted, reload_recovery);
            }
        };
        assert_ne!(was_interrupted, Some(true), "the saved tail looks finished");
        assert!(
            recovery.is_some_and(|offer| {
                !offer.accepted && offer.continuation_message.starts_with(&continuation)
            }),
            "the cut turn must still be offered to its client"
        );

        // The client continues, then replays the same continuation.
        for id in [7, 8] {
            send(
                &mut writer,
                json!({"type":"message", "id":id, "content":"", "system_reminder":continuation}),
            )
            .await;
            loop {
                match receive(&mut reader).await {
                    ServerEvent::Done { id: done } if done == id => break,
                    ServerEvent::Error { message, .. } => panic!("unexpected error: {message}"),
                    _ => {}
                }
            }
            assert_eq!(provider.calls.load(Ordering::SeqCst), 3, "one continuation");
        }
        send(&mut writer, history(9)).await;
        let prompts = loop {
            if let ServerEvent::History {
                id: 9, messages, ..
            } = receive(&mut reader).await
            {
                break messages;
            }
        };
        let replayed = prompts
            .iter()
            .filter(|message| message.content.contains("second prompt"))
            .count();
        assert_eq!(replayed, 1, "the prompt itself is never sent again");
        drop((reader, writer));
        task.await.unwrap().unwrap();

        let (task, mut reader, mut writer) = connect();
        send(
            &mut writer,
            json!({"type":"subscribe", "id":10, "target_session_id":sid}),
        )
        .await;
        assert_eq!(receive_session_id(&mut reader).await, sid);
        send(&mut writer, history(11)).await;
        loop {
            if let ServerEvent::History {
                id: 11,
                reload_recovery,
                ..
            } = receive(&mut reader).await
            {
                assert!(
                    reload_recovery.is_none_or(|offer| offer.accepted),
                    "nothing left to continue"
                );
                break;
            }
        }
        drop((reader, writer));
        task.await.unwrap().unwrap();
    });
    assert_eq!(provider.calls.load(Ordering::SeqCst), 3);
}
