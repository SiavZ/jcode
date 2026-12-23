// Purpose: Exercise pending errors, suppression, retry deduplication, iOS thresholds and explicit resume delivery.
// Invariants: Recovery cancels only the matching error and explicit handoff preserves its session target.
// Outbound module/file tree:
// crates/jcode-app-core/src/mobile_push_tests.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-app-core/src/mobile_push/delivery.rs
// ├── crates/jcode-app-core/src/mobile_push_summary.rs
// ├── crates/jcode-app-core/src/mobile_push_tests/payload_tests.rs
// ├── external: regex [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Mobile push payload, suppression, and explicit handoff regression tests.
#[test]
fn resumed_turn_cancels_pending_failure_push() {
    let token = super::queue_pending_error("push-recovered-turn");
    super::clear_cancelled("push-recovered-turn");
    assert!(!super::finish_pending_error("push-recovered-turn", &token));
}

#[test]
fn resuming_one_session_does_not_hide_another_failure() {
    let recovered = super::queue_pending_error("push-isolated-recovered");
    let stopped = super::queue_pending_error("push-isolated-stopped");
    super::clear_cancelled("push-isolated-recovered");
    assert!(!super::finish_pending_error(
        "push-isolated-recovered",
        &recovered
    ));
    assert!(super::finish_pending_error(
        "push-isolated-stopped",
        &stopped
    ));
}

#[test]
fn stopped_turn_keeps_failure_push() {
    let token = super::queue_pending_error("push-stopped-turn");
    assert!(super::finish_pending_error("push-stopped-turn", &token));
}

#[test]
fn stale_error_cannot_remove_new_failure_push() {
    let old = super::queue_pending_error("push-replaced-turn");
    let new = super::queue_pending_error("push-replaced-turn");
    assert!(!super::finish_pending_error("push-replaced-turn", &old));
    super::mark_cancelled("push-replaced-turn");
    assert!(!super::finish_pending_error("push-replaced-turn", &new));
    super::take_cancelled("push-replaced-turn");
}

use super::*;

#[test]
fn invalid_summary_regex_is_cached_without_panicking() {
    static CACHE: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    assert!(cached_regex(&CACHE, "[").is_none());
    assert!(
        cached_regex(&CACHE, "valid").is_none(),
        "failed initialization is cached"
    );
}

#[test]
fn malformed_error_json_keeps_readable_context() {
    assert_eq!(
        summarize_error("request failed: {not json}: retry later"),
        "request failed: retry later"
    );
    assert_eq!(
        summarize_wake("**Background task stalled** partial"),
        "has been silent for  and may be stuck"
    );
}

#[test]
fn cancelled_marker_survives_poisoned_state() {
    let state = Mutex::new(Some(HashSet::from(["cancelled".to_string()])));
    let result = std::panic::catch_unwind(|| {
        let _guard = state.lock().unwrap();
        panic!("simulate interrupted state update");
    });
    assert!(result.is_err());
    assert!(set_remove(&state, "cancelled"));
    assert!(!set_remove(&state, "cancelled"));
}

#[tokio::test]
async fn explicit_resume_reports_delivery_and_preserves_session_target() {
    use std::io::{Read, Write};
    for (status, body, expected) in [
        (200, r#"{"sent":1,"devices":1}"#, "Mobile notification sent"),
        (
            200,
            r#"{"sent":0,"devices":0}"#,
            "No mobile devices registered",
        ),
        (
            200,
            r#"{"sent":0,"devices":1}"#,
            "No mobile notification was delivered",
        ),
        (200, "not json", "error decoding response body"),
        (401, "{}", "401 Unauthorized"),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0);
                request.extend_from_slice(&buf[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_lowercase();
                    let len: usize = headers
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .unwrap()
                        .parse()
                        .unwrap();
                    if request.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let reason = if status == 200 { "OK" } else { "Unauthorized" };
            write!(stream, "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            String::from_utf8(request).unwrap()
        });
        let payload = build_payload(
            PushKind::Wake,
            "session_resume",
            Some("My task"),
            "Tap to resume",
            None,
        );
        let result = send_mobile_resume("test-key", &base, &payload).await;
        let message = match result {
            Ok(message) => message,
            Err(error) => error.to_string(),
        };
        assert!(
            message.contains(expected),
            "{message:?} should contain {expected:?}"
        );
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /push/send "));
        assert!(
            request
                .to_lowercase()
                .contains("authorization: bearer test-key")
        );
        let body = request.split_once("\r\n\r\n").unwrap().1;
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(json["session_id"], "session_resume");
        assert_eq!(json["kind"], "wake");
    }
}

#[test]
fn mobile_push_repeat_guard_quiets_identical_errors_only() {
    let mut guard = RepeatGuard::default();
    let t0 = Instant::now();
    assert!(!guard.is_repeat("a", "503", t0));
    assert!(guard.is_repeat("a", "503", t0 + Duration::from_secs(60)));
    // Another session, a different error, or any other push in between
    // is news.
    assert!(!guard.is_repeat("b", "503", t0));
    assert!(!guard.is_repeat("a", "401", t0 + Duration::from_secs(61)));
    assert!(guard.is_repeat("a", "401", t0 + Duration::from_secs(62)));
    guard.clear("a");
    assert!(!guard.is_repeat("a", "401", t0 + Duration::from_secs(63)));
    // The quiet window ends on its own.
    assert!(!guard.is_repeat(
        "a",
        "401",
        t0 + Duration::from_secs(64) + REPEAT_ERROR_QUIET
    ));
}

#[test]
fn mobile_push_suppression_window() {
    let now = Instant::now();
    let mut s = Suppression::default();
    assert!(!s.is_suppressed(now));
    s.record_reply(Some(0), now);
    assert!(s.is_suppressed(now + Duration::from_secs(60)));
    assert!(!s.is_suppressed(now + NO_DEVICES_SUPPRESS));
    s.record_reply(Some(0), now);
    s.record_reply(Some(2), now);
    assert!(!s.is_suppressed(now));
    s.record_reply(None, now);
    assert!(!s.is_suppressed(now));
}

#[test]
fn mobile_push_opt_out_and_threshold() {
    assert!(env_opted_out(Some("0")));
    assert!(env_opted_out(Some("false")));
    assert!(!env_opted_out(Some("1")));
    assert!(!env_opted_out(None));
    let sid = "session_mobile_push_test_threshold";
    assert!(!should_push_turn_done(sid, Duration::ZERO));
    assert!(!should_push_turn_done(
        sid,
        MIN_TURN_DURATION_FOR_PUSH - Duration::from_nanos(1)
    ));
    assert!(should_push_turn_done(sid, MIN_TURN_DURATION_FOR_PUSH));
    assert_eq!(threshold_for(true), Duration::ZERO);
}

#[test]
fn mobile_push_ios_sessions_and_cancel_markers() {
    let sid = "session_mobile_push_test_ios";
    assert!(!should_push_turn_done(sid, Duration::from_secs(1)));
    note_client_attached(sid, "jcode-desktop/1.0");
    assert!(!should_push_turn_done(sid, Duration::from_secs(1)));
    note_client_attached(sid, "jcode-ios/0.3.0");
    assert!(should_push_turn_done(sid, Duration::ZERO));

    let c = "session_mobile_push_test_cancel";
    assert!(!take_cancelled(c));
    mark_cancelled(c);
    assert!(take_cancelled(c));
    assert!(!take_cancelled(c));
    mark_cancelled(c);
    clear_cancelled(c);
    assert!(!take_cancelled(c));
}

#[path = "mobile_push_tests/payload_tests.rs"]
mod payload_tests;
