//! Purpose: Exercise real scheduled runner retry and visible cancellation receipts.
//! Invariants: Tests use an isolated home, runtime, socket and no user sessions.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/runner_durable_tests.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/runner.rs
//! ├── crates/jcode-app-core/src/ambient/runner_tests.rs
//! ├── crates/jcode-app-core/src/tool/ambient.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── external: chrono [test]
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! ├── external: tempfile [test]
//! └── external: tokio [test]
use super::*;
use crate::ambient::{self, AmbientManager, DeliveryState, ScheduleRequest};

#[cfg(unix)]
#[tokio::test]
async fn accepted_notification_without_done_has_deadline() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let socket = temp.path().join("stalled.sock");
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &socket);
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut request = String::new();
        BufReader::new(read).read_line(&mut request).await.unwrap();
        assert!(request.contains("notify_session"));
        write
            .write_all(b"{\"type\":\"ack\",\"id\":1}\n")
            .await
            .unwrap();
        std::future::pending::<()>().await;
    });
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    let start = std::time::Instant::now();
    let error = runner
        .notify_live_session_with_timeout("fixture", "wake", Duration::from_millis(40))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("outcome uncertain"), "{error:#}");
    assert!(start.elapsed() < Duration::from_secs(1));
    server.abort();
    let _ = server.await;
}

fn context(owner: &str) -> crate::tool::ToolContext {
    crate::tool::ToolContext {
        session_id: owner.into(),
        message_id: "fixture-message".into(),
        tool_call_id: "fixture-call".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

#[tokio::test]
async fn failed_delivery_requeues_and_list_exposes_uncertain_and_cancelled() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let socket = temp.path().join("absent.sock");
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &socket);
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let mut manager = AmbientManager::new().unwrap();
    let id = manager
        .schedule(ScheduleRequest {
            wake_in_minutes: None,
            wake_at: Some(chrono::Utc::now() - chrono::Duration::seconds(1)),
            context: "isolated delivery failure".into(),
            priority: Priority::Normal,
            target: ScheduleTarget::Session {
                session_id: "missing-fixture-session".into(),
            },
            created_by_session: "fixture-owner".into(),
            working_dir: Some(temp.path().display().to_string()),
            task_description: None,
            relevant_files: vec![],
            git_branch: None,
            additional_context: None,
        })
        .unwrap();
    let provider: Arc<dyn Provider> = Arc::new(TestProvider);
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    runner.deliver_ready_direct_items(&provider).await.unwrap();
    assert_eq!(AmbientManager::new().unwrap().queue().len(), 1);
    assert!(matches!(
        manager.queue_mut().delivery_states().unwrap()[0].1,
        DeliveryState::Retry { .. }
    ));
    assert!(runner.queue_json().await.contains("retry"));
    use crate::tool::Tool;
    let tool = crate::tool::ambient::ScheduleTool::new();
    let visible = tool
        .execute(
            serde_json::json!({"action":"list"}),
            context("fixture-owner"),
        )
        .await
        .unwrap();
    assert!(visible.output.contains(&id));
    let hidden = tool
        .execute(
            serde_json::json!({"action":"list"}),
            context("another-owner"),
        )
        .await
        .unwrap();
    assert!(!hidden.output.contains(&id));
    assert!(!hidden.output.contains("isolated delivery failure"));
    manager.cancel_schedule(&id).unwrap().unwrap();
    assert!(runner.queue_json().await.contains("cancelled"));
    assert!(AmbientManager::new().unwrap().queue().is_empty());
}

fn request(context: &str, target: ScheduleTarget) -> ScheduleRequest {
    ScheduleRequest {
        wake_in_minutes: None,
        wake_at: Some(chrono::Utc::now() - chrono::Duration::seconds(1)),
        context: context.into(),
        priority: Priority::Normal,
        target,
        created_by_session: "fixture".into(),
        working_dir: None,
        task_description: None,
        relevant_files: vec![],
        git_branch: None,
        additional_context: None,
    }
}

#[tokio::test]
async fn cycles_offer_only_due_ambient_work_once_and_fence_incomplete_effects() {
    use crate::ambient::CycleStatus;
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let _runtime = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &temp.path().join("absent.sock"));
    let mut manager = AmbientManager::new().unwrap();
    manager
        .schedule(request("uncertain-task", ScheduleTarget::Ambient))
        .unwrap();
    let queue = manager.queue_mut();
    let claim = queue
        .claim_ambient(chrono::Utc::now())
        .unwrap()
        .pop()
        .unwrap();
    queue.begin_delivery(&claim).unwrap();
    drop(claim);
    manager
        .schedule(request("ready-task", ScheduleTarget::Ambient))
        .unwrap();
    manager
        .schedule(ScheduleRequest {
            wake_at: Some(chrono::Utc::now() + chrono::Duration::hours(1)),
            ..request("future-task", ScheduleTarget::Ambient)
        })
        .unwrap();
    manager
        .schedule(request(
            "direct-task",
            ScheduleTarget::Session {
                session_id: "fixture".into(),
            },
        ))
        .unwrap();
    manager
        .schedule(request(
            "spawn-task",
            ScheduleTarget::Spawn {
                parent_session_id: "fixture".into(),
            },
        ))
        .unwrap();

    let mock = StreamingTestProvider::default();
    mock.queue_response(vec![
        StreamEvent::ToolUseStart {
            id: "end".into(),
            name: "end_ambient_cycle".into(),
        },
        StreamEvent::ToolInputDelta(
            r#"{"summary":"done","memories_modified":0,"compactions":0}"#.into(),
        ),
        StreamEvent::ToolUseEnd,
        StreamEvent::MessageEnd {
            stop_reason: Some("tool_use".into()),
        },
    ]);
    mock.queue_response(vec![
        StreamEvent::TextDelta("Done".into()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".into()),
        },
    ]);
    let provider: Arc<dyn Provider> = Arc::new(mock.clone());
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    for first in [true, false] {
        let result = runner
            .run_cycle_with_visible_launcher(&provider, false, || unreachable!())
            .await
            .unwrap();
        assert_eq!(matches!(result.status, CycleStatus::Complete), first);
        let prompts = std::mem::take(&mut *mock.prompts.lock().unwrap());
        assert!(!prompts.is_empty());
        for prompt in prompts {
            assert_eq!(prompt.contains("ready-task"), first);
            for hidden in ["future-task", "direct-task", "spawn-task", "uncertain-task"] {
                assert!(!prompt.contains(hidden), "{hidden} reached the model");
            }
        }
        if first {
            manager
                .schedule(request("incomplete-task", ScheduleTarget::Ambient))
                .unwrap();
        }
    }
    let receipts = manager.queue_mut().delivery_states().unwrap();
    assert!(matches!(receipts[0].1, DeliveryState::Uncertain { .. }));
    assert!(matches!(receipts[1].1, DeliveryState::Delivered { .. }));
    assert!(
        receipts[2..5]
            .iter()
            .all(|(_, state)| matches!(state, DeliveryState::Pending))
    );
    assert!(matches!(receipts[5].1, DeliveryState::Uncertain { .. }));
}

#[tokio::test]
async fn stale_cycle_recovery_deadlines_and_manual_overrides_survive_reload() {
    use crate::ambient::{AmbientCycleResult, AmbientLock, AmbientState, CycleStatus};
    use chrono::Utc;
    let _guard = crate::storage::lock_test_env();
    let _cache = ResetConfigCache;
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _enabled = EnvVarGuard::unset("JCODE_AMBIENT_ENABLED");
    std::fs::write(
        Config::path().unwrap(),
        "[ambient]\nenabled = true\nvisible = false\n",
    )
    .unwrap();
    Config::invalidate_cache();
    let now = Utc::now();
    let later = now + chrono::Duration::hours(2);
    let mut state = AmbientState {
        status: AmbientStatus::Running {
            detail: "crashed".into(),
        },
        ..Default::default()
    };
    state.save().unwrap();
    let lock = AmbientLock::try_acquire().unwrap().unwrap();
    let mut mgr = AmbientManager::new().unwrap();
    assert!(mgr.begin_cycle().unwrap());
    let result = AmbientCycleResult {
        summary: "done".into(),
        memories_modified: 0,
        compactions: 0,
        proactive_work: None,
        started_at: now,
        ended_at: now,
        status: CycleStatus::Complete,
        conversation: None,
        next_schedule: Some(ScheduleRequest {
            wake_at: None,
            wake_in_minutes: Some(5),
            ..request("five-minute-task", ScheduleTarget::Ambient)
        }),
    };
    mgr.finish_cycle(Some(&result), Some(later)).unwrap();
    drop(lock);
    let due = now + chrono::Duration::minutes(5);
    assert_eq!(
        mgr.state().status,
        AmbientStatus::Scheduled { next_wake: due }
    );
    assert_eq!(mgr.queue().next_ambient, Some(due));
    // Advance only by the runner's chosen sleeps, without a notification.
    let mut clock = now;
    while clock < due {
        let (ready, delay) = super::super::next_poll(&mgr, clock, false);
        assert!(!ready);
        clock += chrono::Duration::from_std(delay).unwrap();
    }
    assert_eq!(clock, due);
    assert!(super::super::next_poll(&mgr, clock, false).0);
    assert!(!super::super::next_poll(&mgr, clock, true).0);
    state.status = AmbientStatus::Scheduled { next_wake: later };
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    for directive in [false, true] {
        state.save().unwrap();
        assert_eq!(AmbientManager::new().unwrap().next_cycle(now), Some(due));
        if directive {
            crate::ambient::add_directive("fixture".into(), "fixture".into()).unwrap();
            assert!(AmbientManager::new().unwrap().should_run());
        }
        runner.trigger().await.unwrap();
        let mut mgr = AmbientManager::new().unwrap();
        assert_eq!(mgr.state().status, AmbientStatus::Idle);
        assert!(mgr.should_run());
        let _lock = AmbientLock::try_acquire().unwrap().unwrap();
        assert!(mgr.begin_cycle().unwrap());
        if directive {
            runner.trigger().await.unwrap();
        } else {
            runner.stop().await.unwrap();
        }
        use crate::tool::Tool;
        crate::tool::ambient::EndAmbientCycleTool::new()
            .execute(
                serde_json::json!({"summary":"checkpoint","memories_modified":0,"compactions":0}),
                context("fixture"),
            )
            .await
            .unwrap();
        let checkpoint = crate::tool::ambient::take_cycle_result().unwrap();
        mgr.finish_cycle(Some(&checkpoint), Some(later)).unwrap();
        let saved = AmbientState::load().unwrap();
        assert_eq!(saved.total_cycles, 1);
        if directive {
            assert_eq!(saved.status, AmbientStatus::Idle);
        } else {
            assert_eq!(saved.status, AmbientStatus::Disabled);
            assert!(!AmbientManager::new().unwrap().should_run());
            assert!(runner.trigger().await.is_err());
        }
    }
}

#[tokio::test]
async fn failed_visible_preparation_and_fenced_batch_remain_retryable() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let mut mgr = AmbientManager::new().unwrap();
    mgr.schedule(request("first", ScheduleTarget::Ambient))
        .unwrap();
    let second = mgr
        .schedule(request("second", ScheduleTarget::Ambient))
        .unwrap();
    let queue = mgr.queue_mut();
    let claims = queue.claim_ambient(chrono::Utc::now()).unwrap();
    assert_eq!(claims.len(), 2);
    queue.remove_by_id(&second).unwrap();
    assert!(!queue.begin_deliveries(&claims).unwrap());
    assert!(matches!(
        queue.delivery_states().unwrap()[0].1,
        DeliveryState::Claimed { .. }
    ));
    drop(claims);

    // Fail the visible prompt write before any provider or process can run.
    ambient::add_directive("keep this reply".into(), "prior".into()).unwrap();
    std::fs::create_dir(crate::ambient::VisibleCycleContext::context_path().unwrap()).unwrap();
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    let provider: Arc<dyn Provider> = Arc::new(TestProvider);
    runner
        .run_cycle_with_visible_launcher(&provider, true, || panic!("launcher must not run"))
        .await
        .unwrap_err();
    assert!(ambient::has_pending_directives());
    let receipts = queue.delivery_states().unwrap();
    let DeliveryState::Retry { retry_at, .. } = receipts[0].1 else {
        panic!("{receipts:?}")
    };
    assert!(matches!(receipts[1].1, DeliveryState::Cancelled { .. }));
    assert_eq!(queue.next_ambient, Some(retry_at));
    assert!(queue.claim_ambient(chrono::Utc::now()).unwrap().is_empty());
    assert_eq!(
        queue.claim_ambient(retry_at).unwrap()[0].item.context,
        "first"
    );
}

#[tokio::test]
async fn directive_write_failure_before_headless_execution_retries_without_effects() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let _runtime = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &temp.path().join("absent.sock"));
    let mut mgr = AmbientManager::new().unwrap();
    mgr.schedule(request("retry-task", ScheduleTarget::Ambient))
        .unwrap();
    ambient::add_directive("retry-reply".into(), "prior".into()).unwrap();
    let path = temp.path().join("ambient/directives.json");
    let _lock = ambient::persistence::journal_lock(&path).unwrap();
    let mock = StreamingTestProvider::default();
    let provider: Arc<dyn Provider> = Arc::new(mock.clone());
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    let error = runner
        .run_cycle_with_visible_launcher(&provider, false, || unreachable!())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("directives.json is busy"));
    assert!(mock.prompts.lock().unwrap().is_empty());
    assert!(ambient::has_pending_directives());
    assert!(matches!(
        mgr.queue_mut().delivery_states().unwrap()[0].1,
        DeliveryState::Retry { .. }
    ));
}

#[tokio::test]
async fn visible_spawn_failure_rechecks_cancellation_and_preserves_late_replies() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", std::path::Path::new("1"));
    let _runtime = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &temp.path().join("absent.sock"));
    let mut mgr = AmbientManager::new().unwrap();
    mgr.schedule(request("surviving-task", ScheduleTarget::Ambient))
        .unwrap();
    let cancelled = mgr
        .schedule(request("cancelled-task", ScheduleTarget::Ambient))
        .unwrap();
    ambient::add_directive("first-reply".into(), "prior".into()).unwrap();
    let mock = StreamingTestProvider::default();
    let provider: Arc<dyn Provider> = Arc::new(mock.clone());
    let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
    let error = runner
        .run_cycle_with_visible_launcher(&provider, true, || {
            let context = ambient::VisibleCycleContext::load().unwrap();
            assert!(context.system_prompt.contains("cancelled-task"));
            assert!(context.system_prompt.contains("first-reply"));
            mgr.cancel_schedule(&cancelled).unwrap().unwrap();
            ambient::add_directive("second-reply".into(), "prior".into()).unwrap();
            Err(std::io::ErrorKind::NotFound.into())
        })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("changed during preparation"));
    assert!(mock.prompts.lock().unwrap().is_empty());
    assert!(
        !ambient::VisibleCycleContext::context_path()
            .unwrap()
            .exists()
    );
    let receipts = mgr.queue_mut().delivery_states().unwrap();
    assert!(matches!(receipts[0].1, DeliveryState::Retry { .. }));
    assert!(matches!(receipts[1].1, DeliveryState::Cancelled { .. }));
    assert_eq!(ambient::directives::pending_directives().len(), 2);

    mgr.schedule(request("fresh-task", ScheduleTarget::Ambient))
        .unwrap();
    runner
        .run_cycle_with_visible_launcher(&provider, true, || {
            ambient::add_directive("late-reply".into(), "prior".into()).unwrap();
            Err(std::io::ErrorKind::NotFound.into())
        })
        .await
        .unwrap();
    let prompts = mock.prompts.lock().unwrap();
    assert!(prompts[0].contains("fresh-task"));
    assert!(prompts[0].contains("first-reply"));
    assert!(prompts[0].contains("second-reply"));
    assert!(!prompts[0].contains("late-reply"));
    assert!(!prompts[0].contains("cancelled-task"));
    let pending = ambient::directives::pending_directives();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].text, "late-reply");
    assert!(matches!(
        mgr.queue_mut().delivery_states().unwrap()[2].1,
        DeliveryState::Uncertain { .. }
    ));
}
