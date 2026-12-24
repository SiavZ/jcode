// Purpose: Check that todo and plan changes sync without a transcript save and reuse cached snapshots.
// Invariants: A plan-only change is sent without sending the messages again.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/background_tests/sidecar_refresh.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/background_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
#[cfg(unix)]
async fn periodic_owner_reuses_large_snapshot_across_peer_saves_and_plan_refreshes() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _env = enable_fixture(home.path(), &listener);
    let client = reqwest::Client::new();
    // A destination change clears progress, so bind it before seeding an ACK.
    sync_pass(&client, false).await.unwrap();
    let id = "large-peer";
    let mut session = fixture(id, 1);
    session.add_message(
        Role::User,
        vec![ContentBlock::ToolResult {
            tool_use_id: "large".into(),
            content: "x".repeat(2 * 1024 * 1024),
            is_error: None,
        }],
    );
    session.save().unwrap();
    let path = crate::session::session_path(id).unwrap();
    let plan = home.path().join("todos/large-peer-plan.json");
    let before = journal::SNAPSHOT_LOADS.get();
    for pass in 0..4 {
        if pass == 2 {
            session.model = Some("new model".into());
            session.add_message(
                Role::Assistant,
                vec![ContentBlock::Text {
                    text: "already uploaded by writer".into(),
                    cache_control: None,
                }],
            );
            session.save().unwrap();
        }
        // The writer has its own dirty set and has already committed its ACK.
        DIRTY_SESSIONS.lock().unwrap().clear();
        let count = session.messages.len();
        let revision = session_revision(&path).unwrap();
        let ack = SessionProgress {
            wire_version: WIRE_VERSION,
            revision: Some(revision.transcript),
            todo_revision: revision.todos,
            mtime_ms: revision.mtime_ms(),
            uploaded: count,
            fingerprint: Some(wire_fingerprint(&wire_messages(&session, 0), count)),
        };
        commit_progress(
            load_state().generation,
            &BTreeMap::from([(id.into(), ack.clone())]),
        )
        .unwrap();
        let title = format!("updated plan {pass}");
        storage::write_json_fast(&plan, &serde_json::json!({"title":title})).unwrap();
        let body = metadata_upload(&client, &listener, id, true).await;
        assert_eq!(body["title"], title);
        if pass >= 2 {
            assert_eq!(body["model"], "new model");
        }
        // The refresh ACKs the new todo revision durably; transcript progress stays.
        let todo_revision = session_revision(&path).unwrap().todos;
        assert_eq!(
            load_state().sessions[id],
            SessionProgress {
                todo_revision,
                ..ack
            }
        );
    }
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "not yet uploaded".into(),
            cache_control: None,
        }],
    );
    session.save().unwrap();
    DIRTY_SESSIONS.lock().unwrap().clear();
    let (pass, ()) = tokio::join!(sync_once(&client), async {
        let (socket, body) = upload_fixture(&listener, id).await;
        assert_eq!(body["messages"][0]["seq"], 3);
        assert_eq!(body["messages"][0]["text"], "not yet uploaded");
        respond(socket, "200 OK", "{}").await;
    });
    assert_eq!(pass.unwrap().messages_uploaded, 1);
    assert_eq!(load_state().sessions[id].uploaded, 4);
    assert_eq!(
        journal::SNAPSHOT_LOADS.get() - before,
        1,
        "only the cold pass may load history"
    );
}

#[tokio::test]
async fn sidecar_refresh_after_external_plan_only_change() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _env = enable_fixture(home.path(), &listener);
    let client = reqwest::Client::new();
    let session = fixture("plan-only", MAX_MESSAGES_PER_UPLOAD + 1);
    let path = home.path().join("todos/plan-only-plan.json");
    let plan = serde_json::json!({"title":"New title", "user_intention":"New intent"});
    let (pass, ()) = tokio::join!(sync_once(&client), async {
        let (socket, first) = upload_fixture(&listener, &session.id).await;
        // An external edit during a long upload has no process-local save hint.
        storage::write_json_fast(&path, &plan).unwrap();
        respond(socket, "200 OK", "{}").await;
        let (socket, last) = upload_fixture(&listener, &session.id).await;
        assert_eq!(last["todo_plan"], first["todo_plan"]);
        respond(socket, "200 OK", "{}").await;
    });
    assert_eq!(pass.unwrap().messages_uploaded, session.messages.len());
    let before = load_state();
    // The refresh ACKs this revision. A later mtime change would be a new
    // revision, so age the plan before it is ACKed.
    File::open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(60))
        .unwrap();
    let body = metadata_upload(&client, &listener, &session.id, true).await;
    assert_eq!(body["title"], "New title");
    assert_eq!(body["todo_plan"], plan);
    no_upload(&client, &listener).await;
    // A cold daemon must not repost historical plans, but should notice a
    // subsequent deletion. Neither a failed refresh nor its backoff is an ACK.
    *SYNC_MEMORY.lock().unwrap() = None;
    no_upload(&client, &listener).await;
    std::fs::remove_file(&path).unwrap();
    metadata_upload(&client, &listener, &session.id, false).await;
    no_upload(&client, &listener).await;
    SYNC_MEMORY
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .failures
        .get_mut(&session.id)
        .unwrap()
        .retry_at = Instant::now();
    let cleared = metadata_upload(&client, &listener, &session.id, true).await;
    assert_eq!(cleared["todo_plan"], serde_json::json!({}));
    assert_eq!(cleared["title"], "plan-only");
    assert_eq!(load_state(), before);
    no_upload(&client, &listener).await;
}

#[tokio::test]
async fn sidecar_refresh_after_legacy_transcript_ack() {
    use crate::todo::TodoItem;
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _env = enable_fixture(home.path(), &listener);
    let client = reqwest::Client::new();
    // A destination change clears progress, so bind it before seeding an ACK.
    sync_pass(&client, false).await.unwrap();
    let id = "large-plan";
    let path = home.path().join("todos/large-plan.json");
    let mut tasks: Vec<_> = (0..5147)
        .map(|i| TodoItem {
            id: i.to_string(),
            content: format!("Task {i}"),
            priority: "high".into(),
            status: "pending".into(),
            ..Default::default()
        })
        .collect();
    for (count, done) in [(1, 5125), (2, 5126)] {
        for task in &mut tasks[..done] {
            task.status = "completed".into();
        }
        storage::write_json_fast(&path, &tasks).unwrap();
        // An older daemon uploads and acknowledges the latest transcript, but
        // omits oversized todo arrays and knows nothing about todo_progress.
        let session = fixture(id, count);
        DIRTY_SESSIONS.lock().unwrap().clear();
        let snapshot = crate::session::session_path(id).unwrap();
        let fingerprint = wire_fingerprint(&wire_messages(&session, 0), count);
        let revision = session_revision(&snapshot).unwrap();
        let progress = SessionProgress {
            wire_version: WIRE_VERSION,
            revision: Some(revision.transcript),
            todo_revision: revision.todos,
            mtime_ms: revision.mtime_ms(),
            uploaded: count,
            // Also exercise an older role rendering with a different digest.
            fingerprint: Some(if count == 1 {
                fingerprint
            } else {
                !fingerprint
            }),
        };
        commit_progress(
            load_state().generation,
            &BTreeMap::from([(id.into(), progress.clone())]),
        )
        .unwrap();
        let body = metadata_upload(&client, &listener, id, true).await;
        assert_eq!(
            body["todo_progress"],
            serde_json::json!({"done": done,"total":5147})
        );
        assert_eq!(body["todos"][0]["id"], done.to_string());
        assert_eq!(load_state().sessions[id], progress);
        no_upload(&client, &listener).await;
    }
}
