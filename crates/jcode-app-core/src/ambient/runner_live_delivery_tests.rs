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
            let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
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
            runner
                .deliver_ready_direct_items(&provider)
                .await
                .expect("deliver scheduled task");
            assert!(
                crate::ambient::AmbientManager::new()
                    .unwrap()
                    .queue()
                    .is_empty()
            );
            assert!(matches!(
                manager.queue_mut().delivery_states().unwrap()[0].1,
                crate::ambient::DeliveryState::Delivered { .. }
            ));
            runner.deliver_ready_direct_items(&provider).await.unwrap();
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
            let error = runner
                .notify_live_session("missing-scheduled-target", "not delivered")
                .await
                .expect_err("unknown target must remain an error");
            assert!(
                error.to_string().contains("not currently live"),
                "{error:#}"
            );
            drop(attached);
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
