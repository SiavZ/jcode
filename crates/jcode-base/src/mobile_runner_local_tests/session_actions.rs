// Purpose: Check the opt-in local session actions and the upload hint of a new phone session.
// Invariants: An action never delivers a prompt and a rejected command starts nothing.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_runner_local_tests/session_actions.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_runner_local_tests.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn opted_in_actions_complete_with_the_new_session_and_never_deliver_a_prompt() {
    use serde_json::json;
    for (kind, expected) in [
        ("local_repo", LocalSessionAction::Repo),
        ("local_home", LocalSessionAction::Home),
        ("local_fork", LocalSessionAction::Fork),
    ] {
        let command = json!({"command": {
            "command_id":"cmd-1", "kind":kind, "session_id":"source", "text":"", "images":[],
            "target":"local", "status":"running", "result_session_id":null, "error":null,
            "created_at":"2026-12-19T00:00:00Z", "claimed_at":"2026-12-19T00:00:01Z", "finished_at":null
        }});
        let (base, server) = api(vec![(200, command), (200, json!({}))]).await;
        let host = FakeHost {
            live: vec![live("source", true)],
            result_id: Some("new-session"),
            ..Default::default()
        };
        assert!(
            run_local_once(&reqwest::Client::new(), &base, "k", "desk", &host)
                .await
                .unwrap()
        );
        let requests = server.await.unwrap();
        assert_eq!(requests[0].body["supports_session_actions"], true);
        assert_eq!(
            requests[1].body,
            json!({"status":"done", "session_id":"new-session"})
        );
        assert_eq!(
            *host.created.lock().unwrap(),
            vec![("source".into(), expected)]
        );
        assert!(host.delivered.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn blank_phone_child_rechecks_presence_after_initial_upload() -> Result<()> {
    use jcode_env::EnvVarGuard;
    use serde_json::json;

    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", home.path());
    let (base, server) = api(vec![
        (
            200,
            json!({"command":{"command_id":"create", "kind":"local_home",
            "session_id":"source", "text":"", "images":[]}}),
        ),
        (200, json!({})),
        (200, json!({"command":null})),
        (200, json!({})),
        (200, json!({"command":null})),
    ])
    .await;
    let _base = EnvVarGuard::set("JCODE_API_BASE", &base);
    let _key = EnvVarGuard::set("JCODE_API_KEY", "fixture-key");
    assert_eq!(crate::subscription_api::configured_api_base(), base);
    mobile_sync::save_state(&mobile_sync::MobileSyncState {
        enabled: true,
        ..Default::default()
    })?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let (_commands, mut wakeups) = events::test_channel();
    let mut host = FakeHost {
        live: vec![live("source", false)],
        result_id: Some("child"),
        ..Default::default()
    };
    let mut child = crate::session::Session::create_with_id("child".into(), None, None);
    child.created_from_phone = true;
    child.is_debug = false;
    child.save_prepared()?;
    assert!(run_local_once(&client, &base, "fixture-key", "desk", &host).await?);
    host.live.push(live("child", false));
    // The immediate post-completion claim only updates existing rows. The
    // child is already live here, but its row does not exist until sync.
    assert!(!run_local_once(&client, &base, "fixture-key", "desk", &host).await?);
    let start = tokio::time::Instant::now();
    let upload = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let report = mobile_sync::sync_once(&client).await.unwrap();
        assert_eq!(report.sessions_uploaded, 1);
        assert_eq!(report.messages_uploaded, 0);
        start.elapsed()
    };
    let reclaim = async {
        wait_for_claim(&mut wakeups, POLL_INTERVAL).await;
        assert!(
            !run_local_once(&client, &base, "fixture-key", "desk", &host)
                .await
                .unwrap()
        );
        start.elapsed()
    };
    let (uploaded, elapsed) = tokio::join!(upload, reclaim);
    let seen = server.await?;
    assert_eq!(seen[1].body, json!({"status":"done", "session_id":"child"}));
    assert_eq!(seen[3].line, "POST /mobile/sessions/child HTTP/1.1");
    assert_eq!(seen[3].body["messages"], json!([]));
    for claim in [&seen[2], &seen[4]] {
        assert_eq!(claim.line, "POST /mobile/commands/claim-local HTTP/1.1");
        assert_eq!(claim.body["sessions"][0]["session_id"], "child");
    }
    eprintln!("Loopback blank child: uploaded at {uploaded:?}, presence rechecked at {elapsed:?}");
    assert!(elapsed < uploaded + Duration::from_secs(1));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn local_upload_hints_coalesce_without_bypassing_error_backoff() {
    let _lock = crate::storage::lock_test_env();
    let (commands, mut wakeups) = events::test_channel();
    for _ in 0..32 {
        mobile_sync::LOCAL_PHONE_SESSION_UPLOADED.notify_one();
    }
    let start = tokio::time::Instant::now();
    let backoff = Duration::from_secs(20);
    wait_for_claim(&mut wakeups, backoff).await;
    assert_eq!(start.elapsed(), backoff);
    // The backoff neither consumed the hint nor turned the burst into a loop.
    wait_for_claim(&mut wakeups, POLL_INTERVAL).await;
    assert_eq!(start.elapsed(), backoff);
    wait_for_claim(&mut wakeups, POLL_INTERVAL).await;
    assert_eq!(start.elapsed(), backoff + POLL_INTERVAL);
    commands.send(1).unwrap();
    wait_for_claim(&mut wakeups, POLL_INTERVAL).await;
    assert_eq!(
        start.elapsed(),
        backoff + POLL_INTERVAL,
        "command hint lost"
    );
}

#[tokio::test]
async fn session_actions_reject_payloads_unreported_sources_unknown_kinds_and_reused_ids() {
    use serde_json::json;
    let client = reqwest::Client::new();
    for (patch, result_id, invoked) in [
        (json!({}), None, false),
        (json!({"text":" "}), Some("new"), false),
        (json!({"text":"private"}), Some("new"), false),
        (json!({"images":[{"data":"private"}]}), Some("new"), false),
        (json!({"cwd":"/private"}), Some("new"), false),
        (json!({"target":"cloud"}), Some("new"), false),
        (json!({"kind":"create"}), Some("new"), false),
        (json!({"session_id":"session_090"}), Some("new"), false),
        (json!({"session_id":null}), Some("new"), false),
        (json!({}), Some("session_000"), true),
        (json!({}), Some("bad/id"), true),
    ] {
        let mut command = json!({"command_id":"cmd-1", "kind":"local_repo", "session_id":"session_000", "text":"", "images":[]});
        command
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        let (base, server) = api(vec![(200, json!({"command":command})), (200, json!({}))]).await;
        let host = FakeHost {
            live: (0..=MAX_REPORTED_SESSIONS)
                .map(|i| live(&format!("session_{i:03}"), false))
                .collect(),
            result_id,
            ..Default::default()
        };
        assert!(
            run_local_once(&client, &base, "k", "desk", &host)
                .await
                .unwrap()
        );
        let requests = server.await.unwrap();
        assert_eq!(
            requests[0].body.get("supports_session_actions").is_some(),
            result_id.is_some()
        );
        assert_eq!(requests[1].body["status"], "failed");
        assert!(!requests[1].body.to_string().contains("private"));
        assert_eq!(!host.created.lock().unwrap().is_empty(), invoked);
        assert!(host.delivered.lock().unwrap().is_empty());
    }
}
