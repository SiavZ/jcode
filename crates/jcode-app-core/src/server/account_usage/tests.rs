// Purpose: Check probe coalescing, safe error statuses, mobile freshness and forced login refresh.
// Invariants: A busy or stale cache must not publish mobile data and a failed lookup must not imply exhaustion.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_usage/tests.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/usage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn account(error: Option<&str>) -> crate::usage::AccountUsageSnapshot {
    crate::usage::AccountUsageSnapshot {
        additional_windows: Vec::new(),
        label: "test".into(),
        email: None,
        exhausted: true,
        primary_label: None,
        five_hour_ratio: Some(1.0),
        secondary_label: None,
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: None,
        resets_at: None,
        error: error.map(str::to_string),
    }
}

#[tokio::test]
async fn mobile_usage_never_waits_for_a_fetch_or_reuses_logged_out_or_stale_accounts() {
    use serde_json::json;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let state = Mutex::new(State::default());
    let usage = || serde_json::to_value(mobile_usage_from(Some(&state))).unwrap();
    assert_eq!(usage(), json!([]));
    assert!(state.try_lock().unwrap().next_fetch.is_none());
    let mut cached = account(None);
    cached.email = Some("local@example.test".into());
    let snapshot = Snapshot {
        openai: vec![wire_snapshot(cached, false)],
        anthropic: vec![wire_snapshot(account(Some("HTTP 429 private")), true)],
    };
    snapshot_with(&state, || async { snapshot }, false).await;
    assert_eq!(
        usage(),
        json!([
            {"provider":"openai", "auth_method":"oauth", "email":"l***l@example.test",
             "status":"exhausted", "windows":[{"label":"5h", "left_pct":0}]},
            {"provider":"anthropic", "auth_method":"oauth", "status":"throttled"}
        ])
    );
    let mut worker = state.try_lock().unwrap();
    assert_eq!(usage(), json!([]));
    let stamp = worker.sample;
    worker.sample = Some((
        Instant::now() - MOBILE_MAX_AGE,
        crate::auth::auth_status_generation(),
    ));
    drop(worker);
    assert_eq!(usage(), json!([]));
    state.try_lock().unwrap().sample = stamp;
    crate::auth::AuthStatus::invalidate_cached_status();
    assert_eq!(usage(), json!([]));
}

#[test]
fn refresh_deadline_and_safe_error_statuses() {
    let now = Instant::now();
    let mut state = State::default();
    assert!(state.due(now));
    state.next_fetch = Some(now + REFRESH);
    assert!(!state.due(now + Duration::from_secs(29)));
    assert!(state.due(now + REFRESH));
    for (raw, safe) in [
        (
            "HTTP 429 secret diagnostic",
            "Couldn't fetch usage (429: lookup throttled)",
        ),
        (
            "HTTP 401 secret diagnostic",
            "Usage authentication failed (401)",
        ),
        ("secret transport diagnostic", "Usage unavailable"),
        (
            "HTTP 429 secret (retry at 2026-01-01T00:00:00Z)",
            "Couldn't fetch usage (429: lookup throttled) (retry at 2026-01-01T00:00:00Z)",
        ),
    ] {
        let account = wire_snapshot(account(Some(raw)), true);
        assert_eq!(account.error.as_deref(), Some(safe));
        assert!(!account.exhausted);
        assert_eq!(account.five_hour_ratio, Some(1.0));
    }
    assert_eq!(
        wire_snapshot(account(None), true).five_hour_ratio,
        Some(1.0)
    );
}

#[test]
fn stale_wire_values_remain_display_only_and_unknown_stays_unknown() {
    let mut known = account(Some("HTTP 429 secret diagnostics"));
    known
        .additional_windows
        .push(crate::protocol::AccountUsageWindow {
            label: "Fable 7d".into(),
            usage_ratio: 0.8,
            resets_at: None,
        });
    known.seven_day_ratio = Some(0.42);
    let stale = wire_snapshot(known.clone(), true);
    assert_eq!(stale.five_hour_ratio, Some(1.0));
    assert_eq!(stale.seven_day_ratio, Some(0.42));
    assert!(stale.error.is_some());
    assert!(!stale.exhausted);
    assert_eq!(stale.additional_windows, known.additional_windows);

    // OpenAI has no equivalent provenance gate yet, so keep its failed
    // wire snapshots unknown rather than broadening this Anthropic fix.
    let unsupported = wire_snapshot(known.clone(), false);
    assert!(unsupported.five_hour_ratio.is_none());
    assert!(unsupported.seven_day_ratio.is_none());
    assert!(unsupported.additional_windows.is_empty());

    known.five_hour_ratio = None;
    known.seven_day_ratio = None;
    let unknown = wire_snapshot(known, true);
    assert!(unknown.five_hour_ratio.is_none());
    assert!(unknown.seven_day_ratio.is_none());
    assert!(unknown.error.is_some());
    assert!(!unknown.exhausted);
}

#[tokio::test]
async fn auth_change_replaces_fresh_login_error_without_waiting_for_poll_deadline() {
    let state = Mutex::new(State {
        snapshot: Snapshot {
            anthropic: vec![wire_snapshot(account(Some("HTTP 401")), true)],
            ..Default::default()
        },
        next_fetch: Some(Instant::now() + REFRESH),
        sample: None,
    });
    let cached = snapshot_with(
        &state,
        || async { panic!("ordinary polls must reuse the fresh daemon snapshot") },
        false,
    )
    .await;
    assert!(cached.anthropic[0].error.is_some());
    let refreshed = snapshot_with(
        &state,
        || async {
            Snapshot {
                anthropic: vec![wire_snapshot(account(None), true)],
                ..Default::default()
            }
        },
        true,
    )
    .await;
    assert!(refreshed.anthropic[0].error.is_none());
    assert!(state.lock().await.next_fetch.unwrap() > Instant::now());
    let cached = snapshot_with(
        &state,
        || async { panic!("the auth refresh must restore ordinary polling coalescing") },
        false,
    )
    .await;
    assert_eq!(cached.anthropic, refreshed.anthropic);
}

#[tokio::test]
async fn simultaneous_clients_coalesce_and_receive_same_snapshot() {
    let state = Mutex::new(State::default());
    let calls = AtomicUsize::new(0);
    let worker = || async {
        calls.fetch_add(1, Ordering::SeqCst);
        tokio::task::yield_now().await;
        Snapshot {
            openai: vec![wire_snapshot(account(None), true)],
            ..Default::default()
        }
    };
    let (first, second) = tokio::join!(
        snapshot_with(&state, worker, false),
        snapshot_with(&state, worker, false)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(first.openai, second.openai);
    assert_eq!(first.openai[0].label, "test");
    state.lock().await.next_fetch = Some(Instant::now() - Duration::from_secs(1));
    let refreshed = snapshot_with(&state, worker, false).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(refreshed.openai, first.openai);
}
