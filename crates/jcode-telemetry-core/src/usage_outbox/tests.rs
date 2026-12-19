// Purpose: Exercise routing, publication, replay, corruption, cleanup and HTTP acknowledgement matching.
// Invariants: Use temporary directories and loopback receipts to verify failed deliveries leave event bytes intact.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/usage_outbox/tests.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

fn payload() -> Value {
    serde_json::json!({"event": "usage_report", "event_id": new_event_id(),
        "id": "install", "input_tokens": 10, "total_tokens": 10})
}

#[test]
fn all_usage_versions_use_only_v2_endpoint() {
    for version in [
        Value::Null,
        serde_json::json!(1),
        serde_json::json!(2),
        serde_json::json!(99),
    ] {
        let mut event = payload();
        event["usage_contract_version"] = version;
        assert_eq!(
            telemetry_endpoint(&event),
            "https://telemetry.jcode.sh/v2/usage"
        );
    }
    assert_eq!(
        telemetry_endpoint(&serde_json::json!({"event":"session_start"})),
        TELEMETRY_ENDPOINT
    );
}

#[test]
fn replay_age_boundary_is_strict_and_unknown_dates_are_not_evicted() {
    let now = DateTime::parse_from_rfc3339("2026-10-17T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    for (timestamp, expected) in [
        ("2026-10-10T10:00:00Z", false),
        ("2026-10-10T09:59:59.999Z", true),
        ("2026-10-17T09:59:59Z", false),
        ("2026-10-18T10:00:00Z", false),
        ("not-a-date", false),
    ] {
        assert_eq!(
            expired(&serde_json::json!({"occurred_at": timestamp}), now),
            expected,
            "{timestamp}"
        );
    }
    assert!(!expired(&payload(), now));
}

#[test]
fn expired_reports_remain_byte_identical_while_fresh_reports_drain() {
    let dir = tempfile::tempdir().unwrap();
    let now = DateTime::parse_from_rfc3339("2026-10-17T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let mut stale = payload();
    stale["occurred_at"] = serde_json::json!("2026-10-01T10:00:00Z");
    let mut fresh = payload();
    fresh["occurred_at"] = serde_json::json!("2026-10-17T10:00:00Z");
    persist(dir.path(), &stale).unwrap();
    persist(dir.path(), &fresh).unwrap();
    let path = dir
        .path()
        .join(format!("{}.json", stale["event_id"].as_str().unwrap()));
    let bytes = std::fs::read(&path).unwrap();
    let mut delivered = Vec::new();
    drain_at(dir.path(), now, |event| {
        delivered.push(event);
        true
    })
    .unwrap();
    assert_eq!(delivered, vec![fresh]);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    drain_at(dir.path(), now, |_| panic!("expired report retried")).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    clear(dir.path()).unwrap();
    assert!(!path.exists());
}

#[test]
fn retries_keep_identical_payload_until_acknowledged() {
    let dir = tempfile::tempdir().unwrap();
    let event = payload();
    persist(dir.path(), &event).unwrap();
    let mut attempts = Vec::new();
    drain(dir.path(), |value| {
        attempts.push(value);
        false
    })
    .unwrap();
    // Reconstruct from disk, just as a new process does after a crash.
    drain(dir.path(), |value| {
        attempts.push(value);
        true
    })
    .unwrap();
    drain(dir.path(), |_| panic!("acknowledged event replayed")).unwrap();
    assert_eq!(attempts, vec![event.clone(), event]);
}

#[test]
fn independent_events_survive_and_staging_files_are_not_delivered() {
    let dir = tempfile::tempdir().unwrap();
    let first = payload();
    let second = payload();
    persist(dir.path(), &first).unwrap();
    persist(dir.path(), &second).unwrap();
    std::fs::write(dir.path().join("interrupted.pending"), b"{").unwrap();
    let mut delivered = Vec::new();
    drain(dir.path(), |value| {
        delivered.push(value);
        true
    })
    .unwrap();
    assert_eq!(delivered.len(), 2);
    assert!(delivered.contains(&first));
    assert!(delivered.contains(&second));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        persist(dir.path(), &first).unwrap();
        let path = dir
            .path()
            .join(format!("{}.json", first["event_id"].as_str().unwrap()));
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn damaged_report_does_not_starve_valid_reports() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("corrupt.json"), b"{").unwrap();
    let event = payload();
    persist(dir.path(), &event).unwrap();
    let mut delivered = Vec::new();
    drain(dir.path(), |value| {
        delivered.push(value);
        true
    })
    .unwrap();
    assert_eq!(delivered, vec![event]);
    assert!(dir.path().join("corrupt.json").exists());
}

#[test]
fn simultaneous_drainers_do_not_deliver_one_event_twice() {
    let dir = tempfile::tempdir().unwrap();
    persist(dir.path(), &payload()).unwrap();
    let attempts = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                drain(dir.path(), |_| {
                    attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    true
                })
                .unwrap();
            });
        }
    });
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn opt_out_deletion_removes_published_and_staged_reports() {
    let dir = tempfile::tempdir().unwrap();
    persist(dir.path(), &payload()).unwrap();
    std::fs::write(dir.path().join("interrupted.pending"), b"{").unwrap();
    clear(dir.path()).unwrap();
    drain(dir.path(), |_| panic!("opted-out report replayed")).unwrap();
    assert!(!dir.path().join("interrupted.pending").exists());
}

#[test]
fn http_receipt_must_be_durable_and_match_both_ids() {
    use std::io::Read;
    fn response(status: &str, body: &str) -> reqwest::blocking::Response {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let wire = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request).unwrap();
            stream.write_all(wire.as_bytes()).unwrap();
        });
        let response = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://{address}/"))
            .timeout(Duration::from_secs(2))
            .send()
            .unwrap();
        server.join().unwrap();
        response
    }
    let event = payload();
    let receipt = serde_json::json!({"durable":true,"id":event["id"],"event_id":event["event_id"]});
    assert!(acknowledged(
        response("200 OK", &receipt.to_string()),
        &event
    ));
    for body in [
        "{}".to_string(),
        "not-json".to_string(),
        serde_json::json!({"durable":false,"id":event["id"],"event_id":event["event_id"]})
            .to_string(),
        serde_json::json!({"durable":true,"id":"other","event_id":event["event_id"]}).to_string(),
        serde_json::json!({"durable":true,"id":event["id"],"event_id":"other"}).to_string(),
    ] {
        assert!(!acknowledged(response("200 OK", &body), &event));
    }
    assert!(!acknowledged(
        response("503 Unavailable", &receipt.to_string()),
        &event
    ));
    // An old server without /v2/usage must retain the disk record even
    // when its response happens to contain a receipt-shaped body.
    let dir = tempfile::tempdir().unwrap();
    persist(dir.path(), &event).unwrap();
    drain(dir.path(), |value| {
        assert_eq!(telemetry_endpoint(&value), TELEMETRY_USAGE_ENDPOINT);
        acknowledged(response("404 Not Found", &receipt.to_string()), &value)
    })
    .unwrap();
    let mut retained = Vec::new();
    drain(dir.path(), |value| {
        retained.push(value);
        true
    })
    .unwrap();
    assert_eq!(retained, vec![event]);
}

#[test]
fn unsafe_event_id_never_becomes_a_path() {
    let dir = tempfile::tempdir().unwrap();
    let mut event = payload();
    event["event_id"] = Value::String("../escape".into());
    assert!(persist(dir.path(), &event).is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
