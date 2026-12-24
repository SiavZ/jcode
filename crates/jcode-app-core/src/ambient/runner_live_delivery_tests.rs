//! Purpose: Verify durable scheduled delivery reaches an attached isolated server client.
//! Invariants: The fixture uses a private socket and persisted test home without a shared daemon.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/runner_live_delivery_tests.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/runner.rs
//! ├── crates/jcode-app-core/src/ambient/runner_tests.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-base/src/session.rs
//! ├── crates/jcode-protocol/src/lib.rs
//! ├── external: std [test]
//! ├── external: tempfile [test]
//! └── external: tokio [test]
use super::*;
use crate::protocol::ServerEvent;
use crate::server::{Client, Server};

// Keep the environment alive until the entire Tokio runtime has been dropped,
// including the daemon's background tasks. No shared daemon or credentials are used.
#[test]
fn scheduled_live_delivery_reaches_subscribed_client() {
    let _guard = crate::storage::lock_test_env();
    let _cache = ResetConfigCache;
    let _enabled = EnvVarGuard::unset("JCODE_AMBIENT_ENABLED");
    let _debug = EnvVarGuard::set_path("JCODE_DEBUG_CONTROL", std::path::Path::new("1"));
    let temp = tempfile::tempdir().expect("isolated server directory");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let _runtime_dir = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let socket = temp.path().join("schedule.sock");
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &socket);
    std::fs::write(
        Config::path().unwrap(),
        "[ambient]\nenabled = true\nvisible = false\npause_on_active_session = true\n",
    )
    .unwrap();
    Config::invalidate_cache();
    let state = crate::ambient::AmbientState {
        status: AmbientStatus::Scheduled {
            next_wake: chrono::Utc::now() + chrono::Duration::hours(1),
        },
        ..Default::default()
    };
    state.save().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let streaming = StreamingTestProvider::default();
            streaming.queue_response(vec![
                StreamEvent::TextDelta("Scheduled live output.".to_string()),
                StreamEvent::MessageEnd { stop_reason: None },
            ]);
            let provider: Arc<dyn Provider> = Arc::new(streaming);
            let server = Server::new_with_paths(
                provider.clone(),
                socket.clone(),
                temp.path().join("schedule-debug.sock"),
            );
            let server_task = tokio::spawn(async move { server.run().await });
            let mut attached = loop {
                if let Ok(client) = Client::connect_with_path(socket.clone()).await {
                    break client;
                }
                assert!(
                    !server_task.is_finished(),
                    "isolated server exited at startup"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            let mut session = Session::create(None, Some("live schedule regression".to_string()));
            session.save().expect("save target session");
            let subscribe_id = attached
                .subscribe_with_info(
                    Some(temp.path().display().to_string()),
                    Some(false),
                    Some(session.id.clone()),
                    false,
                    false,
                )
                .await
                .expect("subscribe observer");
            AmbientRunnerHandle::wait_for_request_done(&mut attached, subscribe_id)
                .await
                .expect("observer subscription ready");
            let mut debug =
                Client::connect_debug_with_path(temp.path().join("schedule-debug.sock"))
                    .await
                    .unwrap();
            async fn command(client: &mut Client, cmd: &str) -> String {
                let request = client.debug_command(cmd, None).await.unwrap();
                loop {
                    if let ServerEvent::DebugResponse { id, ok, output } =
                        client.read_event().await.unwrap()
                        && id == request
                    {
                        assert!(ok, "{output}");
                        return output;
                    }
                }
            }
            let status = command(&mut debug, "ambient:status").await;
            assert!(status.contains("paused: user session active"), "{status}");
            command(&mut debug, "ambient:stop").await;
            let stopped: serde_json::Value =
                serde_json::from_str(&command(&mut debug, "ambient:status").await).unwrap();
            assert_eq!(stopped["enabled"], false);
            assert_eq!(stopped["loop_running"], true);
            assert_eq!(
                command(&mut debug, "ambient:start").await,
                "Ambient mode started"
            );
            assert!(
                command(&mut debug, "ambient:status")
                    .await
                    .contains("paused: user session active")
            );
            let item = ScheduledItem {
                id: "scheduled-live-regression".to_string(),
                scheduled_for: chrono::Utc::now(),
                context: "Report scheduled live output".to_string(),
                priority: Priority::Normal,
                target: ScheduleTarget::Session {
                    session_id: session.id.clone(),
                },
                created_by_session: session.id.clone(),
                created_at: chrono::Utc::now(),
                working_dir: Some(temp.path().display().to_string()),
                task_description: None,
                relevant_files: vec![],
                git_branch: None,
                additional_context: None,
            };
            let mut manager = crate::ambient::AmbientManager::new().unwrap();
            manager.queue_mut().try_push(item.clone()).unwrap();
            command(&mut debug, "ambient:trigger").await;
            while !crate::ambient::AmbientManager::new()
                .unwrap()
                .queue()
                .is_empty()
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(matches!(
                manager.queue_mut().delivery_states().unwrap()[0].1,
                crate::ambient::DeliveryState::Delivered { .. }
            ));
            assert_eq!(
                crate::ambient::AmbientState::load().unwrap().total_cycles,
                0
            );
            let mut saw_text = false;
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    match attached.read_event().await.expect("attached client event") {
                        ServerEvent::TextDelta { text } => {
                            saw_text |= text.contains("Scheduled live output.");
                        }
                        ServerEvent::Done { id: 0 } => break,
                        ServerEvent::Error { message, .. } => panic!("live turn error: {message}"),
                        _ => {}
                    }
                }
            })
            .await
            .expect("scheduled output and Done must reach the original attachment");
            assert!(
                saw_text,
                "live attachment must receive the scheduled response"
            );
            let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
            let error = runner
                .notify_live_session("missing-scheduled-target", "not delivered")
                .await
                .expect_err("unknown target must remain an error");
            assert!(
                error.to_string().contains("not currently live"),
                "{error:#}"
            );
            drop(attached);
            while crate::ambient::AmbientState::load().unwrap().total_cycles == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let status: serde_json::Value =
                serde_json::from_str(&command(&mut debug, "ambient:status").await).unwrap();
            assert_eq!(status["active_user_sessions"], 0);
            assert_eq!(status["total_cycles"], 1);
            server_task.abort();
            let _ = server_task.await;
        })
        .await
        .expect("isolated scheduled delivery test deadline");
    });
}

// Regression for the rooster case: the target exists on disk but no client and
// no loaded agent own it. The daemon used to park the task in the pending
// soft-interrupt store and report success, so nothing ever ran it.
#[test]
fn scheduled_delivery_to_unloaded_session_runs_headless_turn() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("isolated server directory");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let _runtime_dir = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let socket = temp.path().join("schedule.sock");
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &socket);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let streaming = StreamingTestProvider::default();
            streaming.queue_response(vec![
                StreamEvent::TextDelta("Scheduled headless output.".to_string()),
                StreamEvent::MessageEnd { stop_reason: None },
            ]);
            streaming.queue_response(vec![
                StreamEvent::TextDelta("Second scheduled output.".to_string()),
                StreamEvent::MessageEnd { stop_reason: None },
            ]);
            let provider: Arc<dyn Provider> = Arc::new(streaming);
            let server = Server::new_with_paths(
                provider.clone(),
                socket.clone(),
                temp.path().join("schedule-debug.sock"),
            );
            let server_task = tokio::spawn(async move { server.run().await });
            while Client::connect_with_path(socket.clone()).await.is_err() {
                assert!(
                    !server_task.is_finished(),
                    "isolated server exited at startup"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let mut session = Session::create(None, Some("idle schedule regression".to_string()));
            session.save().expect("save target session");
            let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
            let item = |id: &str| ScheduledItem {
                id: id.to_string(),
                scheduled_for: chrono::Utc::now(),
                context: "Report scheduled idle output".to_string(),
                priority: Priority::Normal,
                target: ScheduleTarget::Session {
                    session_id: session.id.clone(),
                },
                created_by_session: session.id.clone(),
                created_at: chrono::Utc::now(),
                working_dir: Some(temp.path().display().to_string()),
                task_description: None,
                relevant_files: vec![],
                git_branch: None,
                additional_context: None,
            };
            // The second task finds the session loaded by the first, with no
            // client or swarm member, and must still run.
            for id in ["scheduled-idle-regression", "scheduled-idle-second"] {
                crate::ambient::AmbientManager::new()
                    .unwrap()
                    .queue_mut()
                    .try_push(item(id))
                    .unwrap();
                runner
                    .deliver_ready_direct_items(&provider)
                    .await
                    .expect("deliver scheduled task");
            }

            assert!(
                crate::soft_interrupt_store::load(&session.id)
                    .unwrap()
                    .is_empty(),
                "the task must run, not park in the pending soft-interrupt store"
            );
            let saved = Session::load(&session.id).expect("reload target session");
            for output in ["Scheduled headless output.", "Second scheduled output."] {
                assert!(
                    saved.messages.iter().any(|message| {
                        message.role == Role::Assistant
                            && message.content_preview().contains(output)
                    }),
                    "scheduled turn {output:?} must be persisted to the session"
                );
            }
            server_task.abort();
            let _ = server_task.await;
        })
        .await
        .expect("isolated idle delivery test deadline");
    });
}

#[tokio::test]
async fn direct_delivery_distinguishes_interruption_from_empty_success_while_stopped() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let socket = temp.path().join("offline.sock");
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &socket);
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    runner.stop().await.unwrap();
    *runner.inner.active_user_sessions.write().await = 1;
    let mut manager = AmbientManager::new().unwrap();
    #[cfg(unix)]
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    for interrupted in [true, false] {
        let mut parent = Session::create(None, None);
        parent.save().unwrap();
        for target in [
            ScheduleTarget::Spawn {
                parent_session_id: parent.id.clone(),
            },
            #[cfg(unix)]
            ScheduleTarget::Session {
                session_id: parent.id.clone(),
            },
        ] {
            manager.schedule(request("wake", target.clone())).unwrap();
            let mock = StreamingTestProvider {
                interrupt_on_bind: interrupted,
                ..Default::default()
            };
            // The reminder prompt reads as a tool result, so each empty reply
            // earns an empty-post-tool continuation up to the cap. Upstream's
            // stream rule needs a MessageEnd for every one of those requests.
            for _ in 0..=crate::agent::Agent::MAX_EMPTY_POST_TOOL_CONTINUATION_ATTEMPTS {
                mock.queue_response(vec![StreamEvent::MessageEnd { stop_reason: None }]);
            }
            let provider: Arc<dyn Provider> = Arc::new(mock);
            let offline = async {
                #[cfg(unix)]
                if matches!(target, ScheduleTarget::Session { .. }) {
                    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
                    let (stream, _) = listener.accept().await.unwrap();
                    let (read, mut write) = stream.into_split();
                    let mut line = String::new();
                    BufReader::new(read).read_line(&mut line).await.unwrap();
                    assert!(line.contains("notify_session"));
                    write
                        .write_all(
                            b"{\"type\":\"error\",\"id\":1,\"message\":\"not currently live\"}\n",
                        )
                        .await
                        .unwrap();
                }
            };
            let (delivery, ()) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(runner.deliver_ready_direct_items(&provider), offline)
            })
            .await
            .unwrap();
            delivery.unwrap();
            let receipts = manager.queue_mut().delivery_states().unwrap();
            match &receipts.last().unwrap().1 {
                DeliveryState::Uncertain { error } if interrupted => {
                    assert!(error.contains("interrupted"), "{error}")
                }
                DeliveryState::Delivered { .. } if !interrupted => {}
                other => panic!("unexpected receipt {other:?}"),
            }
        }
    }
}

#[tokio::test]
async fn cancellation_before_successful_settlement_blocks_workflow_notification() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    let mut manager = AmbientManager::new().unwrap();
    let id = manager
        .schedule(request(
            "wake",
            ScheduleTarget::Session {
                session_id: "fixture".into(),
            },
        ))
        .unwrap();
    let queue = manager.queue_mut();
    let claim = queue.claim_direct().unwrap().unwrap();
    runner
        .deliver_direct_claim(queue, &claim, async {
            // Cancel and return success in one poll so the timer cannot observe it first.
            AmbientManager::new()?.cancel_schedule(&id)?.unwrap();
            Ok(())
        })
        .await
        .unwrap();

    assert!(matches!(
        queue.delivery_states().unwrap()[0].1,
        DeliveryState::Cancelled { .. }
    ));
    let workflows = runner.inner.workflows.lock().unwrap();
    let (store, scope) = workflows.as_ref().unwrap().store();
    let workflow = store
        .get(scope, &ambient::workflow_mirror::workflow_id(&id))
        .unwrap();
    assert_eq!(
        workflow.record.state,
        jcode_workflow_store::types::WorkflowState::Cancelled
    );
    assert!(store.pending_outbox_effects(scope, 1).unwrap().is_empty());
}

/// A message that reaches a cycle after it last read its queue is kept for the
/// next cycle.
#[tokio::test]
async fn message_an_ambient_cycle_never_read_is_kept_for_the_next_one() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let _ambient = enable_ambient();
    let mut manager = AmbientManager::new().unwrap();
    let task = manager
        .schedule(request("first", ScheduleTarget::Ambient))
        .unwrap();
    let waiting = Arc::new(tokio::sync::Notify::new());
    let provider: Arc<dyn Provider> = Arc::new(StreamingTestProvider {
        stall: Some(waiting.clone()),
        ..Default::default()
    });
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            runner.run_cycle_with_visible_launcher(&provider, false, || unreachable!()),
            async {
                waiting.notified().await;
                assert!(runner.inject_message("check the backups", "telegram").await);
                manager.cancel_schedule(&task).unwrap().unwrap();
            }
        )
    })
    .await
    .expect("the cycle ends");
    result.unwrap();
    let kept = crate::ambient::take_pending_directives();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].text.contains("check the backups"));
}

/// A daemon killed in the middle of a cycle leaves the message to the next one,
/// unless the saved transcript shows that the cycle read it.
#[tokio::test]
async fn message_sent_into_a_killed_ambient_cycle_runs_in_the_next_one_only_if_unread() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let _ambient = enable_ambient();
    let waiting = Arc::new(tokio::sync::Notify::new());
    let provider: Arc<dyn Provider> = Arc::new(StreamingTestProvider {
        stall: Some(waiting.clone()),
        ..Default::default()
    });
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    tokio::time::timeout(Duration::from_secs(5), async {
        // Leaving the select drops the cycle, as a kill does.
        tokio::select! {
            _ = runner.run_cycle_with_visible_launcher(&provider, false, || unreachable!()) => {
                panic!("the cycle waits for the model")
            }
            () = async {
                waiting.notified().await;
                assert!(runner.inject_message("check the backups", "telegram").await);
            } => {}
        }
    })
    .await
    .expect("the cycle starts");
    let kept = crate::ambient::directives::pending_directives();
    assert_eq!(kept.len(), 1, "{kept:?}");

    let mut session = crate::session::Session::load(&kept[0].in_reply_to_cycle).unwrap();
    session.add_message(
        crate::message::Role::User,
        vec![crate::message::ContentBlock::Text {
            text: kept[0].text.clone(),
            cache_control: None,
        }],
    );
    session.save().unwrap();
    assert!(!crate::ambient::has_pending_directives(), "it was read");
    assert!(
        crate::ambient::load_directives()[0].consumed,
        "it stays read when the old session is removed"
    );
}
