// Purpose: Check pending, slowdown, denial, expiry and subscription approval responses.
// Invariants: Never persist an unconfirmed mint or expose response bodies in errors.
// Outbound module/file tree:
// crates/jcode-base/src/auth/muse_tests/polling.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/muse/device.rs
// ├── crates/jcode-base/src/auth/muse_tests.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn poll_pending_and_slowdown() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let server = start_stub(vec![
        (400, r#"{"error":"authorization_pending"}"#.to_string()),
        (400, r#"{"error":"slow_down"}"#.to_string()),
    ])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();
    let challenge = challenge_for(&server.base_url);

    assert!(matches!(
        poll_login(&client, &challenge).await.expect("poll"),
        PollOutcome::Pending
    ));
    match poll_login(&client, &challenge).await.expect("poll") {
        PollOutcome::SlowDown { retry_after } => assert_eq!(retry_after, 10),
        other => panic!("expected slowdown, got {other:?}"),
    }

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn poll_denied_and_expired() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let server = start_stub(vec![
        (400, r#"{"error":"access_denied"}"#.to_string()),
        (400, r#"{"error":"expired_token"}"#.to_string()),
    ])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();
    let challenge = challenge_for(&server.base_url);

    assert!(matches!(
        poll_login(&client, &challenge).await.expect("poll"),
        PollOutcome::Denied
    ));
    assert!(matches!(
        poll_login(&client, &challenge).await.expect("poll"),
        PollOutcome::Expired
    ));

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn poll_http_failure_reports_status_without_body() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let server = start_stub(vec![(
        500,
        r#"{"error":"server_error","detail":"SECRET-BODY-MUST-NOT-LEAK"}"#.to_string(),
    )])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();
    let challenge = challenge_for(&server.base_url);

    let err = poll_login(&client, &challenge)
        .await
        .expect_err("must fail");
    let message = format!("{err:#}");
    assert!(message.contains("500"), "{message}");
    assert!(!message.contains("SECRET-BODY-MUST-NOT-LEAK"), "{message}");

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn poll_approval_mints_without_persisting() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let server = start_stub(vec![
        (200, r#"{"access_token":"dca-token-1"}"#.to_string()),
        (200, mint_json("LLM_TEST_KEY_1", Some(true), Some(false))),
    ])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();
    let challenge = challenge_for(&server.base_url);

    // Pure poll: nothing persisted; the caller saves explicitly after its
    // own cancellation checks. Save here to prove the returned
    // credentials are complete and round-trip.
    assert!(!credentials_path().unwrap().exists());
    match poll_login(&client, &challenge).await.expect("poll") {
        PollOutcome::Approved(credentials) => {
            assert_eq!(credentials.api_key, "LLM_TEST_KEY_1");
            assert_eq!(credentials.base_url, EXPECTED_API_BASE_URL);
            save_credentials(&credentials).expect("explicit save");
        }
        other => panic!("expected approval, got {other:?}"),
    }
    let stored = load_credentials().expect("stored credentials");
    assert_eq!(stored.api_key, "LLM_TEST_KEY_1");

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn poll_rejects_unexpected_mint_base_url() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let mut mint = serde_json::json!({
        "api_key": "LLM_TEST_KEY_EVIL",
        "base_url": "https://evil.example/v1",
        "is_subs_active": true,
    })
    .to_string();
    // silence unused-mut warning path clarity
    mint.push_str("");
    let server = start_stub(vec![
        (200, r#"{"access_token":"dca-token-2"}"#.to_string()),
        (200, mint),
    ])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();
    let challenge = challenge_for(&server.base_url);

    let err = poll_login(&client, &challenge)
        .await
        .expect_err("must fail");
    assert!(
        format!("{err:#}").contains("unexpected base URL"),
        "{err:?}"
    );
    assert!(!credentials_path().unwrap().exists());

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn poll_fails_closed_without_active_subscription() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let server = start_stub(vec![
        (200, r#"{"access_token":"dca-token-3"}"#.to_string()),
        (200, mint_json("LLM_TEST_KEY_3", Some(false), Some(false))),
    ])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();
    let challenge = challenge_for(&server.base_url);

    let err = poll_login(&client, &challenge)
        .await
        .expect_err("must fail closed");
    assert!(format!("{err:#}").contains("not active"), "{err:?}");
    assert!(!credentials_path().unwrap().exists());

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn poll_fails_closed_when_payment_unverified() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    // require_payment absent: must fail closed, not silently pass.
    let mint = serde_json::json!({
        "api_key": "LLM_TEST_KEY_4",
        "base_url": EXPECTED_API_BASE_URL,
        "is_subs_active": true,
    })
    .to_string();
    let server = start_stub(vec![
        (200, r#"{"access_token":"dca-token-4"}"#.to_string()),
        (200, mint),
    ])
    .await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();
    let challenge = challenge_for(&server.base_url);

    let err = poll_login(&client, &challenge)
        .await
        .expect_err("must fail closed");
    assert!(
        format!("{err:#}").contains("payment status unverified"),
        "{err:?}"
    );
    assert!(!credentials_path().unwrap().exists());

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn mint_revoked_login_fails_closed() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let server = start_stub(vec![(401, r#"{"error":"invalid_token"}"#.to_string())]).await;
    let _endpoints = use_stub(&server);
    let client = http_client().unwrap();

    let err = mint_credentials(&client, "dca-revoked")
        .await
        .expect_err("must fail");
    assert!(format!("{err:#}").contains("no longer valid"), "{err:?}");

    server.shutdown().await;
    restore_opt_in(previous);
}

#[tokio::test]
async fn mint_rejects_empty_token_without_network() {
    let (_sandbox, previous) = sandbox_with_opt_in();
    let client = http_client().unwrap();
    mint_credentials(&client, "   ")
        .await
        .expect_err("empty token must fail");
    restore_opt_in(previous);
}
