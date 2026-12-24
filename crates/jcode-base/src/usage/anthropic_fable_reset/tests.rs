// Purpose: Exercise Fable grant eligibility, identity checks and concurrent claims with local fixtures.
// Invariants: Require explicit opt-in and retain uncertain claim evidence.
// Outbound module/file tree:
// crates/jcode-base/src/usage/anthropic_fable_reset/tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/usage/anthropic_fable_reset.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

#[test]
fn reset_request_matches_legacy_bytes_after_sources_drop_without_sending() {
    for value in ["", "dummy-id", "雪\"\\\n\u{0000}"] {
        let source = value.to_owned();
        let expected = serde_json::to_vec(&serde_json::json!({
            "program": "cedar_ember", "grant_id": source, "request_id": source
        }))
        .unwrap();
        let builder = reqwest::Client::new()
            .post("https://example.invalid/reset")
            .json(&super::ResetRequest {
                grant_id: &source,
                program: "cedar_ember",
                request_id: &source,
            });
        drop(source);
        let request = builder.build().unwrap();
        assert_eq!(request.body().unwrap().as_bytes().unwrap(), expected);
    }
}

fn fixture() -> Status {
    serde_json::from_value(serde_json::json!({
        "eligible":true,"at_limit":true,"exhausted":["seven_day_overage_included"],
        "grants":[{"id":"fable_launch","resets_left":2,"starts_at":null,
            "ends_at":"2027-03-09T07:59:00Z","clears":["five_hour","seven_day_overage_included"],
            "paused":false,"usable_now":true,"gives_back_weekly":true,"blocking":[]}]
    }))
    .unwrap()
}
#[test]
fn actual_cli_schema_selects_fable_not_session_grants() {
    let mut value = fixture();
    let now = chrono::DateTime::parse_from_rfc3339("2026-11-10T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert!(eligible_grant(&value, now).is_some());
    value.grants[0].gives_back_weekly = false;
    assert!(eligible_grant(&value, now).is_none());
}
#[test]
fn refuse_non_exhaustion_blocking_expiry_and_unrelated_limits() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-11-10T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let mut value = fixture();
    value.at_limit = false;
    assert!(eligible_grant(&value, now).is_none());
    value = fixture();
    value.exhausted = vec!["five_hour".into()];
    assert!(eligible_grant(&value, now).is_none());
    value = fixture();
    value.exhausted = vec!["seven_day_sonnet".into()];
    assert!(eligible_grant(&value, now).is_none());
    value = fixture();
    value.grants[0].blocking.push("seven_day".into());
    assert!(eligible_grant(&value, now).is_none());
    value = fixture();
    value.grants[0].ends_at = Some("bad".into());
    assert!(eligible_grant(&value, now).is_none());
    value = fixture();
    value.grants[0].ends_at = Some("2025-01-01T00:00:00Z".into());
    assert!(eligible_grant(&value, now).is_none());
}
#[test]
fn profile_requires_both_verified_identities() {
    assert!(profile_identity(&serde_json::json!({"account":{"uuid":"acct"}})).is_err());
    assert_eq!(
        profile_identity(
            &serde_json::json!({"account":{"uuid":"acct"},"organization":{"uuid":"org"}})
        )
        .unwrap(),
        ("acct".into(), "org".into())
    );
}
#[test]
fn fable_automatic_reset_is_independently_opt_in() {
    assert!(!crate::config::ProviderConfig::default().anthropic_auto_fable_reset);
}

async fn mock(
    fail_claim: bool,
    weekly: bool,
) -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    tokio::task::JoinHandle<()>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = requests.clone();
    let task = tokio::spawn(async move {
        let mut spent = false;
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            loop {
                let mut buf = [0; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&bytes);
                if let Some((headers, body)) = text.split_once("\r\n\r\n") {
                    let len = headers
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .and_then(|s| s.parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if body.len() >= len {
                        break;
                    }
                }
            }
            let text = String::from_utf8(bytes).unwrap();
            let (code, body) = if text.starts_with("GET /api/oauth/profile ") {
                (
                    200,
                    serde_json::json!({"account":{"uuid":"account-1"},"organization":{"uuid":"org-1"}}),
                )
            } else if text.starts_with("GET /api/oauth/usage?cedar_ember=1&skip_spend=1 ") {
                let mut status = serde_json::to_value(fixture_json()).unwrap();
                if weekly {
                    status["exhausted"] = serde_json::json!(["seven_day"]);
                }
                if spent && !fail_claim {
                    status["at_limit"] = false.into();
                    status["exhausted"] = serde_json::json!([]);
                }
                (200, serde_json::json!({"cedar_ember":status}))
            } else {
                assert!(text.starts_with("POST /api/organizations/org-1/reset_rate_limits "));
                let body: serde_json::Value =
                    serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1).unwrap();
                assert_eq!(body["program"], "cedar_ember");
                assert_eq!(body["grant_id"], "fable_launch");
                uuid::Uuid::parse_str(body["request_id"].as_str().unwrap()).unwrap();
                spent = true;
                (
                    if fail_claim { 500 } else { 200 },
                    serde_json::json!({"result":"reset","cleared":["seven_day_overage_included"]}),
                )
            };
            assert!(
                text.to_ascii_lowercase()
                    .contains("authorization: bearer pinned-token")
            );
            seen.lock().unwrap().push(text);
            let body = body.to_string();
            stream.write_all(format!("HTTP/1.1 {code} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        }
    });
    (base, requests, task)
}

fn fixture_json() -> serde_json::Value {
    serde_json::json!({"eligible":true,"at_limit":true,"exhausted":["seven_day_overage_included"],
            "grants":[{"id":"fable_launch","resets_left":2,"starts_at":null,
                "ends_at":"2099-03-09T07:59:00Z","clears":["five_hour","seven_day_overage_included"],
                "paused":false,"usable_now":true,"gives_back_weekly":true,"blocking":[]}]})
}

#[tokio::test]
async fn concurrent_agents_spend_one_grant_only_after_verified_clear() {
    // A reset clears the usage cache of the current home.
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (base, seen, server) = mock(false, false).await;
    let dir = tempfile::tempdir().unwrap();
    let client = reset_client().unwrap();
    let (a, b) = tokio::join!(
        redeem(&client, &base, "pinned-token", "one", dir.path()),
        redeem(
            &client,
            &base,
            "pinned-token",
            "alias-same-account",
            dir.path()
        )
    );
    assert!(a.unwrap());
    assert!(b.unwrap());
    assert!(
        !redeem(&client, &base, "pinned-token", "one", dir.path())
            .await
            .unwrap()
    );
    assert_eq!(
        seen.lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("POST "))
            .count(),
        1
    );
    assert!(!std::fs::read_dir(dir.path()).unwrap().any(|e| {
        e.unwrap()
            .path()
            .extension()
            .is_some_and(|e| e == "pending")
    }));
    server.abort();
}

#[tokio::test]
async fn uncertain_claim_is_suppressed_on_retry_and_restart() {
    // A reset clears the usage cache of the current home.
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (base, seen, server) = mock(true, false).await;
    let dir = tempfile::tempdir().unwrap();
    let client = reset_client().unwrap();
    assert!(
        redeem(&client, &base, "pinned-token", "one", dir.path())
            .await
            .is_err()
    );
    // A new client has no process-local attempt state. The durable marker wins.
    assert!(
        !redeem(
            &reset_client().unwrap(),
            &base,
            "pinned-token",
            "other-alias",
            dir.path()
        )
        .await
        .unwrap()
    );
    assert_eq!(
        seen.lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("POST "))
            .count(),
        1
    );
    assert!(std::fs::read_dir(dir.path()).unwrap().any(|e| {
        e.unwrap()
            .path()
            .extension()
            .is_some_and(|e| e == "pending")
    }));
    server.abort();
}

#[tokio::test]
async fn fable_weekly_refund_recovers_without_zeroing_whole_weekly_window() {
    // A reset clears the usage cache of the current home.
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (base, seen, server) = mock(false, true).await;
    let dir = tempfile::tempdir().unwrap();
    assert!(
        redeem(
            &reset_client().unwrap(),
            &base,
            "pinned-token",
            "one",
            dir.path()
        )
        .await
        .unwrap()
    );
    assert_eq!(
        seen.lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("POST "))
            .count(),
        1
    );
    server.abort();
}
