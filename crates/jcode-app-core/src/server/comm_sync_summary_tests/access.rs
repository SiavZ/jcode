// Purpose: Exercise busy agents, absent or corrupt history, identity mismatches and result limits.
// Invariants: Enforce same-swarm access, recheck contention after disk reads and never leak another session’s summary.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_sync_summary_tests/access.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn busy_host_errors_instead_of_serving_saved_summary() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let mut saved = session();
    read_completed(&mut saved, "saved.txt");
    saved.save().expect("save fixture");
    let agent = hosted(saved).await;
    let _busy = agent.lock().await;
    let event = request(&sessions(Some(agent.clone())), &members(), None).await;
    assert!(
        matches!(event, ServerEvent::Error { id: 71, retry_after_secs: Some(1), message, .. } if message.contains("busy"))
    );
}

#[tokio::test]
async fn saved_summary_requires_same_swarm_access() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let mut saved = session();
    read_completed(&mut saved, "saved.txt");
    saved.save().expect("save fixture");
    let members = members();
    members.write().await.get_mut("requester").unwrap().swarm_id = Some("other-swarm".into());
    let event = request(&sessions(None), &members, None).await;
    assert!(
        matches!(event, ServerEvent::Error { message, retry_after_secs: None, .. } if message.contains("not in the same swarm"))
    );
}

#[tokio::test]
async fn durable_summary_respects_limit_including_zero() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let mut saved = session();
    for file in ["first.txt", "second.txt", "third.txt"] {
        read_completed(&mut saved, file);
    }
    saved.save().expect("save fixture");
    let sessions = sessions(None);
    let members = members();
    let result = calls(request(&sessions, &members, Some(1)).await);
    assert_eq!(result.len(), 1);
    assert!(result[0].brief_output.contains("third.txt"));
    assert!(calls(request(&sessions, &members, Some(0)).await).is_empty());
}

#[tokio::test]
async fn missing_or_corrupt_saved_only_summary_errors_without_context() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let sessions = sessions(None);
    let members = members();
    let path = crate::session::session_path("summary-fixture").expect("fixture path");
    for corrupt in [false, true] {
        if corrupt {
            std::fs::create_dir_all(path.parent().unwrap()).expect("session directory");
            std::fs::write(&path, "private-corrupt-fixture").expect("corrupt disposable snapshot");
        }
        let event = request(&sessions, &members, None).await;
        assert!(
            matches!(event, ServerEvent::Error { id: 71, message, retry_after_secs: None, .. }
            if message == "Session 'summary-fixture' summary is unavailable")
        );
    }
}

#[tokio::test]
async fn idle_live_summary_survives_missing_or_corrupt_persistence() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let mut live = session();
    read_completed(&mut live, "live-only.txt");
    let sessions = sessions(Some(hosted(live).await));
    let members = members();
    let path = crate::session::session_path("summary-fixture").expect("fixture path");
    for saved in [
        &path,
        &crate::session::session_journal_path("summary-fixture").unwrap(),
    ] {
        if saved.exists() {
            std::fs::remove_file(saved).expect("remove constructor-persisted fixture history");
        }
    }
    assert!(
        Session::load("summary-fixture").is_err(),
        "missing case must have no readable durable history"
    );
    for corrupt in [false, true] {
        if corrupt {
            std::fs::create_dir_all(path.parent().unwrap()).expect("session directory");
            std::fs::write(&path, "private-corrupt-fixture").expect("corrupt disposable snapshot");
        }
        let result = calls(request(&sessions, &members, None).await);
        assert_eq!(result.len(), 1);
        assert!(result[0].brief_output.contains("live-only.txt"));
    }
}

#[tokio::test]
async fn snapshot_identity_cannot_bypass_same_swarm_access() {
    let _lock = crate::storage::lock_test_env();
    for live in [false, true] {
        let _home = TestHome::new();
        let agent = if live {
            let mut session = session();
            read_completed(&mut session, "live-only.txt");
            Some(hosted(session).await)
        } else {
            None
        };
        let mut wrong = session();
        wrong.id = "outside-swarm".into();
        wrong.updated_at += chrono::Duration::days(1);
        read_completed(&mut wrong, "private-outside-swarm.txt");
        let path = crate::session::session_path("summary-fixture").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_vec(&wrong).unwrap()).unwrap();
        assert_eq!(
            Session::load("summary-fixture").unwrap().id,
            "outside-swarm"
        );
        let response = request(&sessions(agent), &members(), None).await;
        if live {
            let result = calls(response);
            assert_eq!(result.len(), 1);
            assert!(result[0].brief_output.contains("live-only.txt"));
        } else {
            assert!(matches!(response, ServerEvent::Error { message, .. }
                if message == "Session 'summary-fixture' summary is unavailable"));
        }
    }
}

#[test]
fn summary_rechecks_busy_host_after_io_and_releases_the_session_registry() {
    use std::future::Future;
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    for initially_loaded in [false, true] {
        runtime.block_on(async {
        let mut saved = session();
        read_completed(&mut saved, "saved.txt");
        saved.save().unwrap();
        let agent = hosted(saved).await;
        let extra = hosted(Session::create_with_id("other-host".into(), None, None)).await;
        let sessions = sessions(initially_loaded.then(|| agent.clone()));
        let members = members();
        let (unblock, blocked) = std::sync::mpsc::channel::<()>();
        let (entered, ready) = tokio::sync::oneshot::channel();
        let blocker = tokio::task::spawn_blocking(move || {
            entered.send(()).unwrap();
            let _ = blocked.recv();
        });
        ready.await.unwrap();
        let (queued, acknowledged) = tokio::sync::oneshot::channel();
        let task = {
            let sessions = sessions.clone(); let members = members.clone();
            tokio::spawn(async move {
                let response = request(&sessions, &members, None);
                tokio::pin!(response);
                // Earlier awaits only read uncontended maps; the disk worker is queued.
                std::future::poll_fn(|cx| {
                    assert!(response.as_mut().poll(cx).is_pending());
                    std::task::Poll::Ready(())
                }).await;
                queued.send(()).unwrap();
                response.await
            })
        };
        acknowledged.await.unwrap();
        let registration = tokio::time::timeout(Duration::from_secs(1), sessions.register_new("other-host".into(), extra)).await;
        if !initially_loaded {
            sessions.register_new("summary-fixture".into(), agent.clone()).await.unwrap();
        }
            let busy = agent.lock().await;
        unblock.send(()).unwrap();
        blocker.await.unwrap();
        let response = task.await.unwrap();
        drop(busy);
        assert!(registration.is_ok(), "summary kept the registry read lock during disk I/O");
        assert!(registration.unwrap().is_ok());
        assert!(matches!(response, ServerEvent::Error { message, retry_after_secs: Some(1), .. } if message.contains("busy")));
    });
    }
}
