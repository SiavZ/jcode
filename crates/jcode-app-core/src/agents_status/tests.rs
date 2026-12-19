// Purpose: Verify the agents status tracker orders and truncates snapshots, tracks plan progress, debounces, backs off on errors and sanitizes host ids.
// Invariants: Workers are excluded where expected, error states expire after their TTL, and an unavailable host source falls back to the next one.
// Outbound module/file tree:
// crates/jcode-app-core/src/agents_status/tests.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn snapshot_orders_and_truncates() {
    let mut t = Tracker::default();
    let now = Instant::now();
    t.turn_started("a", "Fix login", now);
    t.tool_started("a", "bash", now);
    t.turn_started("b", &"x".repeat(200), now);
    t.waiting("b", "needs input", now);
    t.turn_started("c", "C", now);
    t.turn_finished("c", Some("boom"), now);
    t.turn_started("d", "D", now);
    t.turn_finished("d", None, now);
    let snap = t.snapshot("host1");
    let ids: Vec<_> = snap
        .sessions
        .iter()
        .map(|s| s.session_id.as_str())
        .collect();
    assert_eq!(ids, ["b", "c", "a"]);
    assert_eq!(snap.sessions[2].detail, "bash");
    assert_eq!(snap.sessions[0].title.chars().count(), TITLE_MAX);
    let json = serde_json::to_value(&snap).unwrap();
    assert_eq!(json["sessions"][1]["state"], "error");
    assert_eq!(json["host"], "host1");
    assert!(!json["origin"].as_str().unwrap_or("").is_empty());
}

#[test]
fn plan_progress_and_worker_exclusion() {
    let mut t = Tracker::default();
    let now = Instant::now();
    t.turn_started("root", "Root", now);
    t.turn_started("w", "Worker", now);
    t.mark_worker("w", now);
    let p = TodoProgress {
        done: 2,
        active: 1,
        total: 5,
    };
    t.plan_updated("root", Some("Live Activity"), Some(p), now);
    t.turn_finished("root", Some("x"), now);
    t.turn_started("root", "Root", now);
    let snap = t.snapshot("h");
    assert_eq!(snap.sessions.len(), 1);
    assert_eq!(snap.sessions[0].plan.as_deref(), Some("Live Activity"));
    assert_eq!(snap.sessions[0].todos, Some(p));
    let json = serde_json::to_value(&snap).unwrap();
    assert_eq!(json["sessions"][0]["todos"]["total"], 5);
}

#[test]
fn debounce_heartbeat_and_final_empty() {
    let mut t = Tracker::default();
    let t0 = Instant::now();
    assert!(t.next_due().is_none());
    t.turn_started("a", "A", t0);
    t.tool_started("a", "bash", t0 + Duration::from_millis(500));
    assert!(t.take_due("h", t0 + Duration::from_secs(1)).is_none());
    let at = t0 + DEBOUNCE;
    let snap = t.take_due("h", at).expect("due after debounce");
    assert_eq!(snap.sessions.len(), 1);
    t.record_result(&snap, true, at);
    assert_eq!(t.next_due(), Some(at + HEARTBEAT));
    t.turn_finished("a", None, at + Duration::from_secs(10));
    let end = at + Duration::from_secs(10) + DEBOUNCE;
    let snap = t.take_due("h", end).expect("final empty");
    assert!(snap.sessions.is_empty());
    t.record_result(&snap, true, end);
    assert!(t.next_due().is_none(), "no heartbeat after empty");
}

#[test]
fn errors_back_off() {
    let mut t = Tracker::default();
    let t0 = Instant::now();
    t.turn_started("a", "A", t0);
    let snap = t.take_due("h", t0 + DEBOUNCE).unwrap();
    t.record_result(&snap, false, t0 + DEBOUNCE);
    assert_eq!(t.next_due(), Some(t0 + DEBOUNCE + ERROR_BACKOFF_MIN));
    t.record_result(&snap, false, t0 + DEBOUNCE);
    assert_eq!(t.next_due(), Some(t0 + DEBOUNCE + ERROR_BACKOFF_MIN * 2));
}

#[test]
fn error_state_expires_after_ttl() {
    let mut t = Tracker::default();
    let t0 = Instant::now();
    t.turn_started("a", "A", t0);
    t.turn_finished("a", Some("boom"), t0);
    t.turn_started("b", "B", t0);
    let snap = t.take_due("h", t0 + DEBOUNCE).unwrap();
    t.record_result(&snap, true, t0 + DEBOUNCE);
    assert_eq!(t.next_due(), Some(t0 + DEBOUNCE + HEARTBEAT));
    t.last_sent = Some(t0 + ERROR_TTL);
    assert_eq!(
        t.next_due(),
        Some(t0 + ERROR_TTL),
        "expiry wakes the worker"
    );
    t.expire(t0 + ERROR_TTL - Duration::from_secs(1));
    assert_eq!(t.snapshot("h").sessions.len(), 2);
    t.expire(t0 + ERROR_TTL);
    let snap = t.take_due("h", t0 + ERROR_TTL + DEBOUNCE).unwrap();
    let ids: Vec<_> = snap
        .sessions
        .iter()
        .map(|s| s.session_id.as_str())
        .collect();
    assert_eq!(ids, ["b"]);
}

#[test]
fn unavailable_host_source_allows_fallback() {
    assert_eq!(
        host_source(Err::<String, _>("missing"), "test-source"),
        None
    );
    assert_eq!(
        host_source(Ok::<_, std::io::Error>("host".to_string()), "test-source"),
        Some("host".to_string())
    );
}

#[test]
fn host_is_sanitized() {
    assert_eq!(sanitize_host(" my host!\n"), "my-host-");
    assert_eq!(sanitize_host(""), "jcode-host");
    assert_eq!(sanitize_host(&"a".repeat(100)).len(), 64);
}
