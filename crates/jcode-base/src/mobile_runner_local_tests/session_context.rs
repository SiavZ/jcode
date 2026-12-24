// Purpose: Check the session context and machine limits that a claim reports for each live session.
// Invariants: Context stays with its own session and raw or malformed identity, route and path values are dropped.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_runner_local_tests/session_context.rs
// ├── crates/jcode-base/src/mobile_runner_context.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_runner_local_tests.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn context_stays_with_each_reported_session_without_affecting_claims() {
    use crate::mobile_runner::MobileRuntime::{Local, Serverless};
    use jcode_provider_core::ResolvedCredential::{ApiKey, Oauth};
    use serde_json::json;
    let (base, server) = api(vec![
        (200, message("session_api", "still deliver")),
        (200, json!({})),
    ])
    .await;
    let oauth = LiveSessionContext::new(
        Some(Serverless),
        Some("Jcode Cloud".into()),
        Some("demo".into()),
        Some("vendor/model".into()),
        Some(Oauth),
        Some("s***e@example.test".into()),
    )
    .unwrap();
    let api_context = LiveSessionContext::new(
        Some(Local),
        Some("desk".into()),
        None,
        None,
        Some(ApiKey),
        Some("u*@example.test".into()),
    )
    .unwrap();
    let host = FakeHost {
        live: vec![
            live("session_api", false),
            live("session_empty", false),
            live("session_oauth", false),
            live("session_oauth", true),
        ],
        contexts: HashMap::from([
            ("session_api".into(), api_context),
            ("session_oauth".into(), oauth.clone()),
            ("not_reported".into(), oauth),
        ]),
        ..Default::default()
    };
    assert!(
        run_local_once(&reqwest::Client::new(), &base, "k", "desk", &host)
            .await
            .unwrap()
    );
    let requests = server.await.unwrap();
    assert_eq!(
        requests[0].body,
        json!({"machine":"desk", "supports_images":true, "sessions":[
            {"session_id":"session_oauth","busy":true,"context":{"runtime":"serverless",
             "execution_machine":"Jcode Cloud","repo":"demo","model":"vendor/model",
             "auth_method":"oauth","account_masked_email":"s***e@example.test"}},
            {"session_id":"session_api","busy":false,"context":{"runtime":"local",
             "execution_machine":"desk","auth_method":"api_key"}},
            {"session_id":"session_empty","busy":false}
        ]})
    );
    assert_eq!(
        requests[1].body,
        json!({"status":"done","session_id":"session_api"})
    );
    assert_eq!(host.delivered.lock().unwrap().len(), 1);
}

#[test]
fn context_drops_raw_or_malformed_identity_routes_and_paths() {
    use jcode_provider_core::ResolvedCredential::Oauth;
    let masked = |email: &str| {
        serde_json::to_value(LiveSessionContext::new(
            None,
            None,
            None,
            None,
            Some(Oauth),
            Some(email.into()),
        ))
        .unwrap()
    };
    for bad in [
        "nickname",
        "raw@example.test",
        "a*@invalid@example.test",
        "t***z@/tmp/path",
        "a**@example.test",
        "a*@example.test\n",
        &format!("a*@{}", "a".repeat(252)),
    ] {
        assert_eq!(masked(bad), serde_json::json!({"auth_method":"oauth"}));
    }
    for good in ["a*@test.example", "é***界@example.test"] {
        assert_eq!(masked(good)["account_masked_email"], good);
    }
    for model in [
        "unknown",
        "openai (runtime.jcode.sh)",
        "openai-oauth@private:model",
        "https://private/model",
        "sk-private",
        "model\r",
        &"m".repeat(201),
    ] {
        assert!(
            LiveSessionContext::new(
                None,
                Some("C:\\dir".into()),
                Some("/private/repo".into()),
                Some(model.into()),
                None,
                Some("a*@example.test".into())
            )
            .is_none()
        );
    }
}

#[tokio::test]
async fn machine_limits_are_read_once_on_the_first_reported_context_and_delivery_continues() {
    use serde_json::json;
    let (base, server) = api(vec![
        (200, message("session_080", "hello")),
        (200, json!({})),
    ])
    .await;
    let machine = "🖥".repeat(200);
    let context = LiveSessionContext::new(
        Some(crate::mobile_runner::MobileRuntime::Local),
        Some(machine.clone()),
        Some(machine.clone()),
        Some(machine.clone()),
        Some(jcode_provider_core::ResolvedCredential::Oauth),
        Some(format!("a***b@{}", "界".repeat(248))),
    )
    .unwrap();
    let sessions: Vec<_> = (0..100)
        .rev()
        .map(|i| live(&format!("session_{i:03}"), i == 90 || i == 91))
        .collect();
    let account = serde_json::from_value(json!({
        "label":"private-slot", "email":format!("private@{}", "界".repeat(248)),
        "exhausted":false, "five_hour_ratio":0.25,
    }))
    .unwrap();
    let host = FakeHost {
        contexts: sessions
            .iter()
            .filter(|s| s.session_id != "session_090")
            .map(|s| (s.session_id.clone(), context.clone()))
            .collect(),
        live: sessions,
        usage: LiveAccountUsage::from_snapshots(&[], &vec![account; 100], &Default::default(), 1),
        ..Default::default()
    };
    assert!(
        run_local_once(
            &reqwest::Client::new(),
            &base,
            "fixture-key",
            &machine,
            &host
        )
        .await
        .unwrap()
    );
    let requests = server.await.unwrap();
    assert_eq!(host.usage_reads.load(Ordering::Relaxed), 1);
    assert_eq!(host.delivered.lock().unwrap().len(), 1);
    assert!(requests[0].auth.ends_with("Bearer fixture-key"));
    assert!(requests[0].body_bytes.len() < 4 * 1024 * 1024);
    let sessions = requests[0].body["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), MAX_REPORTED_SESSIONS);
    assert_eq!(sessions[0]["session_id"], "session_090");
    assert!(sessions[0].get("context").is_none());
    assert_eq!(sessions[1]["session_id"], "session_091");
    let usage = &sessions[1]["context"]["account_usage"];
    assert!(serde_json::to_vec(usage).unwrap().len() <= 8192);
    assert_eq!(usage[0]["windows"], json!([{"label":"5h", "left_pct":75}]));
    assert!(!usage.to_string().contains("private"));
    assert!(
        sessions[2..]
            .iter()
            .all(|s| s["context"].get("account_usage").is_none())
    );
    assert_eq!(
        requests[1].body,
        json!({"status":"done","session_id":"session_080"})
    );
}

#[test]
fn report_keeps_busy_sessions_under_the_cap_and_drops_invalid_ids() {
    let mut sessions: Vec<_> = (0..120)
        .map(|i| live(&format!("session_{i:03}"), false))
        .collect();
    sessions.push(live("session_busy", true));
    sessions.push(live("session_busy", true));
    sessions.push(live("session_busy", false));
    sessions.push(live("bad id", true));
    let reported = report(sessions);
    assert_eq!(reported.len(), MAX_REPORTED_SESSIONS);
    assert_eq!(reported[0], live("session_busy", true));
    assert_eq!(
        reported
            .iter()
            .filter(|s| s.session_id == "session_busy")
            .count(),
        1
    );
    assert!(reported.iter().all(|s| s.session_id != "bad id"));
}
