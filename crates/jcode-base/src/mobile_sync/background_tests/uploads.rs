// Purpose: Check first uploads, priority saves, stalled requests and chunk retries against a loopback server.
// Invariants: Saves stay within their account and partial progress is never committed.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/background_tests/uploads.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/background_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: futures [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn only_first_successful_local_phone_upload_hints_presence() {
    use futures::FutureExt;

    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _env = enable_fixture(home.path(), &listener);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let hinted = || {
        LOCAL_PHONE_SESSION_UPLOADED
            .notified()
            .now_or_never()
            .is_some()
    };
    let mut child = Session::create_with_id("phone-child".into(), None, None);
    child.is_debug = false;
    child.created_from_phone = true;
    for (title, success, expected) in [
        ("failed", false, false),
        ("retry", true, true),
        ("renamed", true, false),
    ] {
        child.custom_title = Some(title.into());
        child.save_prepared().unwrap();
        assert!(!hinted(), "save alone must not wake the runner");
        metadata_upload(&client, &listener, &child.id, success).await;
        assert_eq!(hinted(), expected, "{title}");
    }
    assert_eq!(load_state().sessions[&child.id].uploaded, 0);

    let ordinary = fixture("ordinary", 1);
    let pass = sync_pass(&client, false);
    tokio::pin!(pass);
    let (socket, _) = tokio::select! {
        result = &mut pass => panic!("ordinary upload skipped: {result:?}"),
        request = upload_fixture(&listener, &ordinary.id) => request,
    };
    respond(socket, "200 OK", "{}").await;
    assert_eq!(pass.await.unwrap().sessions_uploaded, 1);
    assert!(!hinted());

    let _cloud = EnvVarGuard::set("JCODE_CLOUD_MACHINE", "1");
    let mut cloud = Session::create_with_id("cloud".into(), None, None);
    cloud.is_debug = false;
    cloud.created_from_phone = true;
    cloud.save_prepared().unwrap();
    metadata_upload(&client, &listener, &cloud.id, true).await;
    assert!(!hinted());
}

#[tokio::test]
async fn hidden_history_waits_for_first_wire_message_then_syncs_metadata() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _env = enable_fixture(home.path(), &listener);
    let client = reqwest::Client::new();
    let mut session = fixture("hidden-context", 0);
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "<system-reminder>context</system-reminder>".into(),
            cache_control: None,
        }],
    );
    timeout(Duration::from_secs(5), async {
        for title in ["initial", "refresh", "legacy"] {
            if title == "legacy" {
                // Older clients acknowledged hidden entries with an empty POST.
                let mut state = load_state();
                let progress = state.sessions.get_mut(&session.id).unwrap();
                progress.uploaded = session.messages.len();
                progress.fingerprint = Some(wire_fingerprint(&[], progress.uploaded));
                save_state(&state).unwrap();
            }
            session.custom_title = Some(title.into());
            session.save().unwrap();
            tokio::select! {
                result = sync_once(&client) => assert_eq!(result.unwrap(), SyncReport::default()),
                _ = listener.accept() => panic!("{title}: attempted to upload hidden history"),
            }
        }

        session.add_message(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "fixture-call".into(),
                content: String::new(),
                is_error: None,
            }],
        );
        session.save().unwrap();
        let (pass, ()) = tokio::join!(sync_pass(&client, false), async {
            let (socket, body) = upload_fixture(&listener, &session.id).await;
            assert_eq!(body["messages"][0]["seq"], 1);
            assert_eq!(body["messages"][0]["role"], "tool");
            respond(socket, "200 OK", "{}").await;
        });
        assert_eq!(pass.unwrap().messages_uploaded, 1);

        session.custom_title = Some("renamed".into());
        session.save().unwrap();
        let (pass, ()) = tokio::join!(sync_pass(&client, false), async {
            let (socket, body) = upload_fixture(&listener, &session.id).await;
            assert_eq!(body["title"], "renamed");
            assert_eq!(body["messages"], serde_json::json!([]));
            respond(socket, "200 OK", "{}").await;
        });
        assert_eq!(pass.unwrap().sessions_uploaded, 1);
        assert_eq!(load_state().sessions[&session.id].uploaded, 2);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn fresh_upload_and_commit_bypass_stalled_request_without_overlapping_same_session() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _env = enable_fixture(home.path(), &listener);
    let client = reqwest::Client::new();
    let mut slow = fixture("slow", 1);
    timeout(Duration::from_secs(5), async {
        let (pass, ()) = tokio::join!(sync_pass(&client, false), async {
            let (held, _) = upload_fixture(&listener, "slow").await;
            slow.add_message(
                Role::Assistant,
                vec![ContentBlock::Text {
                    text: "during".into(),
                    cache_control: None,
                }],
            );
            slow.save().unwrap();
            let started = Instant::now();
            fixture("fresh", 1);
            let (fresh, _) = timeout(Duration::from_secs(1), upload_fixture(&listener, "fresh"))
                .await
                .unwrap();
            eprintln!(
                "held upload to fresh upload: {} ms",
                started.elapsed().as_millis()
            );
            respond(fresh, "200 OK", "{}").await;
            while !load_state().sessions.contains_key("fresh") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(!load_state().sessions.contains_key("slow"));
            assert!(timeout(SYNC_DEBOUNCE * 2, listener.accept()).await.is_err());
            respond(held, "200 OK", "{}").await;
        });
        assert_eq!(pass.unwrap().sessions_uploaded, 2);
        assert_eq!(load_state().sessions["slow"].uploaded, 1);
        let (pass, ()) = tokio::join!(sync_pass(&client, false), async {
            let (tail, body) = upload_fixture(&listener, "slow").await;
            assert_eq!(body["messages"][0]["seq"], 1);
            respond(tail, "200 OK", "{}").await;
        });
        assert_eq!(pass.unwrap().messages_uploaded, 1);
        assert_eq!(load_state().sessions["slow"].uploaded, 2);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn priority_saves_do_not_cross_account_boundaries() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _env = enable_fixture(home.path(), &listener);
    let client = reqwest::Client::new();
    fixture("previous-account", 1);
    timeout(Duration::from_secs(4), async {
        let (result, ()) = tokio::join!(sync_pass(&client, false), async {
            let (held, _) = upload_fixture(&listener, "previous-account").await;
            let _changed = EnvVarGuard::set("JCODE_API_KEY", "new-fixture-account");
            fixture("new-account", 1);
            assert!(timeout(SYNC_DEBOUNCE * 2, listener.accept()).await.is_err());
            respond(held, "200 OK", "{}").await;
        });
        assert_eq!(result.unwrap().sessions_uploaded, 1);
        assert!(DIRTY_SESSIONS.lock().unwrap().remove("new-account"));
        assert!(!load_state().sessions.contains_key("new-account"));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn retry_skips_only_verified_acknowledged_chunks_and_never_commits_partial_progress() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _env = enable_fixture(home.path(), &listener);
    let client = reqwest::Client::new();
    for (id, rewrite) in [("append", false), ("rewrite", true)] {
        let mut session = fixture(id, MAX_MESSAGES_PER_UPLOAD + 1);
        timeout(Duration::from_secs(5), async {
            let (first, ()) = tokio::join!(sync_pass(&client, false), async {
                let (chunk, body) = upload_fixture(&listener, id).await;
                assert_eq!(body["messages"][0]["seq"], 0);
                respond(chunk, "200 OK", "{}").await;
                let (tail, body) = upload_fixture(&listener, id).await;
                assert_eq!(body["messages"][0]["seq"], MAX_MESSAGES_PER_UPLOAD);
                respond(tail, "503 Unavailable", "{}").await;
            });
            assert_eq!(
                first.unwrap(),
                SyncReport {
                    sessions_uploaded: 0,
                    messages_uploaded: MAX_MESSAGES_PER_UPLOAD,
                    errors: 1
                }
            );
            assert!(!load_state().sessions.contains_key(id));
            if rewrite {
                let mut messages = session.messages.clone();
                messages[0].content = vec![ContentBlock::Text {
                    text: "changed".into(),
                    cache_control: None,
                }]
                .into();
                session.replace_messages(messages);
            }
            session.add_message(
                Role::Assistant,
                vec![ContentBlock::Text {
                    text: "latest".into(),
                    cache_control: None,
                }],
            );
            session.save().unwrap();
            let (retry, ()) = tokio::join!(sync_pass(&client, false), async {
                if rewrite {
                    let (chunk, body) = upload_fixture(&listener, id).await;
                    assert_eq!(body["messages"][0]["seq"], 0);
                    assert_eq!(body["messages"][0]["text"], "changed");
                    respond(chunk, "200 OK", "{}").await;
                }
                let (tail, body) = upload_fixture(&listener, id).await;
                assert_eq!(body["messages"][0]["seq"], MAX_MESSAGES_PER_UPLOAD);
                assert_eq!(body["messages"][1]["text"], "latest");
                respond(tail, "200 OK", "{}").await;
            });
            assert_eq!(
                retry.unwrap().messages_uploaded,
                if rewrite {
                    MAX_MESSAGES_PER_UPLOAD + 2
                } else {
                    2
                }
            );
            let progress = load_state().sessions[id].clone();
            assert_eq!(progress.uploaded, MAX_MESSAGES_PER_UPLOAD + 2);
            assert_eq!(
                progress.fingerprint,
                Some(wire_fingerprint(
                    &wire_messages(&session, 0),
                    progress.uploaded
                ))
            );
        })
        .await
        .unwrap();
    }
}
