// Purpose: Exercise in-flight disable cycles, concurrent progress updates and event-driven sync during reconciliation.
// Invariants: Retain fresh writes and prevent stale progress or a disabled generation from reviving uploads.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync_tests/notifications.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/background.rs
// ├── crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn disable_reenable_during_upload_fences_remaining_chunks_and_progress() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let _env = TestEnv::set(&[
        ("JCODE_HOME", home.path().as_os_str()),
        ("JCODE_API_KEY", std::ffi::OsStr::new("test-key")),
        ("JCODE_API_BASE", std::ffi::OsStr::new(&base)),
    ]);
    DIRTY_SESSIONS.lock().unwrap().clear();
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    let mut session = Session::create_with_id("generation-cycle".into(), None, None);
    session.is_debug = false; // Model an ordinary user record inside this private fixture.
    session.messages = (0..MAX_MESSAGES_PER_UPLOAD + 1)
        .map(|index| {
            let mut message = msg(
                Role::User,
                vec![ContentBlock::Text {
                    text: "visible".into(),
                    cache_control: None,
                }],
            );
            message.id = format!("message-{index}");
            message
        })
        .collect();
    session.save().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 8192];
        loop {
            let count = socket.read(&mut buffer).await.unwrap();
            assert_ne!(count, 0);
            bytes.extend_from_slice(&buffer[..count]);
            if let Some(start) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                let header = String::from_utf8_lossy(&bytes[..start]);
                let length: usize = header
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|n| n.trim().parse().unwrap())
                    })
                    .unwrap();
                if bytes.len() >= start + 4 + length {
                    break;
                }
            }
        }
        save_state(&MobileSyncState::default()).unwrap();
        save_state(&MobileSyncState {
            enabled: true,
            ..Default::default()
        })
        .unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(250), listener.accept())
                .await
                .is_err(),
            "old generation must not send its second chunk"
        );
    });
    let report = sync_once(&reqwest::Client::new()).await.unwrap();
    assert_eq!(report.messages_uploaded, MAX_MESSAGES_PER_UPLOAD);
    assert_eq!(report.sessions_uploaded, 0);
    server.await.unwrap();
    assert!(load_state().enabled);
    assert!(load_state().sessions.is_empty());
    DIRTY_SESSIONS.lock().unwrap().clear();
}

#[test]
fn disabled_dirty_hints_are_bounded_without_reading_sync_state() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = TestEnv::set(&[("JCODE_HOME", home.path().as_os_str())]);
    DIRTY_SESSIONS.lock().unwrap().clear();
    for index in 0..MAX_DIRTY_SESSIONS * 2 {
        notify_session_persisted(&format!("disabled-{index}"));
    }
    notify_session_persisted("../invalid");
    let mut dirty = DIRTY_SESSIONS.lock().unwrap();
    assert_eq!(dirty.len(), MAX_DIRTY_SESSIONS);
    assert!(dirty.contains(&format!("disabled-{}", MAX_DIRTY_SESSIONS * 2 - 1)));
    assert!(!home.path().join("mobile_sync.json").exists());
    dirty.clear();
}

#[test]
fn state_commits_merge_concurrent_progress_and_never_reenable() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = TestEnv::set(&[("JCODE_HOME", home.path().as_os_str())]);
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    let generation = load_state().generation;
    let progress = |uploaded, mtime_ms| SessionProgress {
        uploaded,
        mtime_ms,
        ..Default::default()
    };
    let stale = BTreeMap::from([("first".into(), progress(1, 1))]);
    commit_progress(
        generation,
        &BTreeMap::from([("second".into(), progress(2, 2))]),
    )
    .unwrap();
    commit_progress(generation, &stale).unwrap();
    assert_eq!(load_state().sessions.len(), 2);
    commit_progress(
        generation,
        &BTreeMap::from([("first".into(), progress(3, 3))]),
    )
    .unwrap();
    commit_progress(generation, &stale).unwrap();
    assert_eq!(load_state().sessions["first"].uploaded, 3);
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let writers: Vec<_> = (0..8)
        .map(|index| {
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                commit_progress(
                    generation,
                    &BTreeMap::from([(format!("parallel-{index}"), progress(index, 10))]),
                )
                .unwrap();
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    assert_eq!(load_state().sessions.len(), 10);
    save_state(&MobileSyncState::default()).unwrap();
    commit_progress(generation, &stale).unwrap();
    assert!(!load_state().enabled);
    assert!(load_state().sessions.is_empty());
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    commit_progress(generation, &stale).unwrap();
    assert!(
        load_state().sessions.is_empty(),
        "old opt-in generation cannot restore wiped progress"
    );
}

#[tokio::test]
async fn persistence_notifications_upload_under_one_second_and_retain_inflight_writes() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let _env = TestEnv::set(&[
        ("JCODE_HOME", home.path().as_os_str()),
        ("JCODE_API_KEY", std::ffi::OsStr::new("test-key")),
        ("JCODE_API_BASE", std::ffi::OsStr::new(&base)),
    ]);
    let (requests_tx, mut requests) = tokio::sync::mpsc::channel(8);
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0; 4096];
            let body_start = loop {
                let count = socket.read(&mut buffer).await.unwrap();
                assert_ne!(count, 0);
                bytes.extend_from_slice(&buffer[..count]);
                if let Some(index) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    break index + 4;
                }
            };
            let header = String::from_utf8_lossy(&bytes[..body_start]);
            let length: usize = header
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|s| s.trim().parse().unwrap())
                })
                .unwrap();
            while bytes.len() < body_start + length {
                let count = socket.read(&mut buffer).await.unwrap();
                assert_ne!(count, 0);
                bytes.extend_from_slice(&buffer[..count]);
            }
            let body: serde_json::Value =
                serde_json::from_slice(&bytes[body_start..body_start + length]).unwrap();
            let (release, wait) = tokio::sync::oneshot::channel::<()>();
            requests_tx.send((body, release)).await.unwrap();
            wait.await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .await
                .unwrap();
        }
    });
    // Explicitly disabled, so the startup entitlement check must not contact
    // the upload-only fixture before manual enablement.
    save_state(&MobileSyncState {
        opted_out: true,
        ..Default::default()
    })
    .unwrap();
    let background = tokio::spawn(background_sync());
    // Consume the initial reconciliation while disabled.
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut session = Session::create_with_id("event-sync".into(), None, None);
    session.is_debug = false; // Model an ordinary user record inside this private fixture.
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "first".into(),
            cache_control: None,
        }],
    );
    session.save().unwrap();
    assert!(!is_enabled());
    assert!(
        tokio::time::timeout(Duration::from_millis(220), requests.recv())
            .await
            .is_err()
    );
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    let started = std::time::Instant::now();
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "second".into(),
            cache_control: None,
        }],
    );
    session.save().unwrap();
    for title in ["coalesce one", "coalesce two", "coalesce final"] {
        session.custom_title = Some(title.into());
        session.save().unwrap();
    }
    let (first, release) = tokio::time::timeout(Duration::from_secs(1), requests.recv())
        .await
        .unwrap()
        .unwrap();
    eprintln!(
        "mobile persistence-to-upload notification: {}ms",
        started.elapsed().as_millis()
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(first["messages"].as_array().unwrap().len(), 2);
    assert_eq!(first["title"], "coalesce final");
    // Persist while the first upload is still blocked in the network.
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "during-upload".into(),
            cache_control: None,
        }],
    );
    session.save().unwrap();
    release.send(()).unwrap();
    let (second, release) = tokio::time::timeout(Duration::from_secs(1), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second["messages"].as_array().unwrap().len(), 1);
    assert_eq!(second["messages"][0]["seq"], 2);
    assert_eq!(second["messages"][0]["text"], "during-upload");
    release.send(()).unwrap();
    // Progress persistence itself must not schedule another upload.
    assert!(
        tokio::time::timeout(Duration::from_millis(350), requests.recv())
            .await
            .is_err()
    );
    assert_eq!(load_state().sessions["event-sync"].uploaded, 3);
    // Simulate a writer in another process: no notification hook in this
    // process, so only the reconciliation path can discover the update.
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "external writer".into(),
            cache_control: None,
        }],
    );
    let path = home.path().join("sessions/event-sync.json");
    storage::write_json_fast(&path, &session).unwrap();
    session = Session::load_from_path(&path).unwrap();
    let reconcile = tokio::spawn(async { sync_once(&reqwest::Client::new()).await.unwrap() });
    let (external, release) = tokio::time::timeout(Duration::from_secs(1), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(external["messages"].as_array().unwrap().len(), 1);
    assert_eq!(external["messages"][0]["text"], "external writer");
    release.send(()).unwrap();
    assert_eq!(reconcile.await.unwrap().messages_uploaded, 1);
    // Old snapshots have no local dirty hints, as with another process's
    // backlog. Block the first old upload, then durably save a fresh session.
    for id in ["old-a", "old-b", "old-c"] {
        let mut old = Session::create_with_id(id.into(), None, None);
        old.is_debug = false; // Model an ordinary user record inside this private fixture.
        old.custom_title = Some(id.into());
        old.messages = vec![msg(
            Role::User,
            vec![ContentBlock::Text {
                text: id.into(),
                cache_control: None,
            }],
        )];
        storage::write_json_fast(&home.path().join(format!("sessions/{id}.json")), &old).unwrap();
    }
    let reconcile = tokio::spawn(async { sync_once(&reqwest::Client::new()).await.unwrap() });
    let (old, release) = tokio::time::timeout(Duration::from_secs(1), requests.recv())
        .await
        .unwrap()
        .unwrap();
    let old_id = old["title"].as_str().unwrap().to_owned();
    assert!(old_id.starts_with("old-"));
    let mut fresh = Session::create_with_id("fresh-save".into(), None, None);
    fresh.is_debug = false; // Model an ordinary user record inside this private fixture.
    fresh.custom_title = Some("fresh-save".into());
    fresh.messages = vec![msg(
        Role::User,
        vec![ContentBlock::Text {
            text: "fresh".into(),
            cache_control: None,
        }],
    )];
    fresh.save().unwrap();
    release.send(()).unwrap();
    let (next, release) = tokio::time::timeout(Duration::from_secs(1), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        next["title"], "fresh-save",
        "fresh save must bypass old backlog"
    );
    assert_eq!(reconcile.await.unwrap().sessions_uploaded, 1);
    assert_eq!(load_state().sessions[&old_id].uploaded, 1);
    release.send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(220)).await;
    // The next periodic-style pass resumes the unvisited backlog, without
    // uploading the completed old session again.
    let resume = tokio::spawn(async { sync_once(&reqwest::Client::new()).await.unwrap() });
    for _ in 0..2 {
        let (remaining, release) = tokio::time::timeout(Duration::from_secs(1), requests.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(remaining["title"].as_str().unwrap().starts_with("old-"));
        assert_ne!(remaining["title"], old_id);
        release.send(()).unwrap();
    }
    assert_eq!(resume.await.unwrap().sessions_uploaded, 2);
    session.custom_title = Some("metadata only".into());
    session.save().unwrap();
    let (metadata, release) = tokio::time::timeout(Duration::from_secs(1), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(metadata["title"], "metadata only");
    assert!(metadata["messages"].as_array().unwrap().is_empty());
    // A disable racing an upload must not be undone by its completion.
    save_state(&MobileSyncState::default()).unwrap();
    release.send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(220)).await;
    assert!(!load_state().enabled);
    assert!(load_state().sessions.is_empty());
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "disabled".into(),
            cache_control: None,
        }],
    );
    session.save().unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(250), requests.recv())
            .await
            .is_err()
    );
    background.abort();
    server.abort();
    let _ = background.await;
    let _ = server.await;
}
