// Purpose: Check exact state reuse, account listing failures and opt-out behavior and supply shared sync fixtures.
// Invariants: Restore process environment, isolate state files and compare cached reads with backup-aware uncached reads.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/auto_enable.rs
// ├── crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_tests/bounded_wire_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/images.rs
// ├── crates/jcode-base/src/mobile_sync_tests/structured.rs
// ├── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
#[path = "mobile_sync_tests/bounded_wire_tests.rs"]
mod bounded_wire;

use super::*;
use jcode_session_types::StoredMessage;

// The pre-cache implementation remains the output oracle, including storage's
// backup recovery behavior rather than a permissive top-level enabled parser.
fn uncached_mobile_state() -> MobileSyncState {
    let path = state_path().unwrap();
    if !path.exists() {
        return MobileSyncState::default();
    }
    storage::read_json(&path).unwrap_or_default()
}

#[path = "mobile_sync_tests/images.rs"]
mod images;
#[path = "mobile_sync_tests/structured.rs"]
mod structured;
#[test]
fn parsed_state_reuse_matches_old_output_and_reads_current_bytes() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = TestEnv::set(&[("JCODE_HOME", home.path().as_os_str())]);
    let path = state_path().unwrap();
    let valid = r#"{"enabled":true,"generation":7,"sessions":{"one":{"uploaded":3,"mtime_ms":9}}}"#;
    std::fs::write(&path, valid).unwrap();
    let first = load_state_snapshot();
    assert!(Arc::ptr_eq(&first, &load_state_snapshot()));
    assert_eq!(*first, uncached_mobile_state());
    let mut owned = load_state();
    owned.sessions.clear();
    assert_eq!(load_state().sessions.len(), 1);

    // Equal byte length and identical mtime still require fresh authorization.
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, valid.replace("\"generation\":7", "\"generation\":8")).unwrap();
    std::fs::File::open(&path)
        .unwrap()
        .set_modified(before)
        .unwrap();
    assert_eq!(load_state(), uncached_mobile_state());
    assert!(!sync_still_enabled(7));
    assert!(sync_still_enabled(8));
    std::fs::write(&path, valid.replace("true", "null")).unwrap();
    std::fs::File::open(&path)
        .unwrap()
        .set_modified(before)
        .unwrap();
    assert_eq!(load_state(), uncached_mobile_state());
    assert!(!is_enabled());
    for contents in [
        r#"{"enabled":true,"generation":7,"sessions":{"bad":{"uploaded":"oops","mtime_ms":9}}}"#,
        r#"{"enabled":true,"sessions":{"bad":{"uploaded":3}}}"#,
        r#"{"enabled":true,"sessions":[]}"#,
        "{",
    ] {
        std::fs::write(&path, contents).unwrap();
        assert_eq!(load_state(), uncached_mobile_state());
        assert!(!is_enabled());
        assert!(!sync_still_enabled(7));
    }
    std::fs::write(&path, valid).unwrap();
    assert!(sync_still_enabled(7));
    save_state(&MobileSyncState::default()).unwrap();
    assert!(!sync_still_enabled(7));
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    assert!(is_enabled());
    assert!(!sync_still_enabled(7));
    assert!(sync_still_enabled(9));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(load_state(), uncached_mobile_state());
    assert!(!is_enabled());
}

#[test]
fn parsed_state_reuse_scopes_path_caps_retention_and_preserves_backup_recovery() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let _env = TestEnv::set(&[("JCODE_HOME", home.path().as_os_str())]);
    let path = state_path().unwrap();
    let valid = r#"{"enabled":true,"generation":4}"#;
    std::fs::write(&path, valid).unwrap();
    let first = load_state_snapshot();
    {
        let _other_env = TestEnv::set(&[("JCODE_HOME", other.path().as_os_str())]);
        std::fs::write(state_path().unwrap(), valid).unwrap();
        let second = load_state_snapshot();
        assert_eq!(*first, *second);
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(
            PARSED_STATE.lock().unwrap().as_ref().unwrap().path,
            state_path().unwrap()
        );
    }
    let oversized = format!("{}{}", valid, " ".repeat(MAX_CACHED_STATE_BYTES));
    std::fs::write(&path, oversized).unwrap();
    assert_eq!(load_state(), uncached_mobile_state());
    assert!(PARSED_STATE.lock().unwrap().is_none());
    std::fs::write(path.with_extension("bak"), valid).unwrap();
    std::fs::write(&path, r#"{"enabled":true,"sessions":{"bad":null}}"#).unwrap();
    assert_eq!(load_state().generation, 4);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), valid);
    assert_eq!(load_state(), uncached_mobile_state());
    std::fs::write(path.with_extension("bak"), "{").unwrap();
    std::fs::write(&path, "{").unwrap();
    assert_eq!(load_state(), uncached_mobile_state());
    assert!(!is_enabled());
}

#[test]
#[ignore = "paired warmed filesystem benchmark, run with --ignored --nocapture"]
fn benchmark_exact_state_reuse() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = TestEnv::set(&[("JCODE_HOME", home.path().as_os_str())]);
    for count in [0, 32, 1300] {
        let mut state = MobileSyncState {
            enabled: true,
            generation: 42,
            ..Default::default()
        };
        for i in 0..count {
            state.sessions.insert(
                format!("session-{i:04}"),
                SessionProgress {
                    wire_version: WIRE_VERSION,
                    uploaded: 200,
                    mtime_ms: 123456789,
                    revision: Some([123456789, 10000, 123456790, 1000]),
                    todo_revision: None,
                    fingerprint: Some(123456789),
                },
            );
        }
        std::fs::write(
            state_path().unwrap(),
            serde_json::to_vec_pretty(&state).unwrap(),
        )
        .unwrap();
        assert_eq!(load_state(), uncached_mobile_state());
        for _ in 0..20 {
            std::hint::black_box(uncached_mobile_state());
            std::hint::black_box(load_state_snapshot());
        }
        let mut old = Vec::new();
        let mut cached = Vec::new();
        for round in 0..12 {
            for optimized in if round % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            } {
                let started = Instant::now();
                for _ in 0..200 {
                    if optimized {
                        std::hint::black_box(sync_still_enabled(42));
                    } else {
                        let state = uncached_mobile_state();
                        std::hint::black_box(state.enabled && state.generation == 42);
                    }
                }
                if optimized {
                    cached.push(started.elapsed().as_nanos());
                } else {
                    old.push(started.elapsed().as_nanos());
                }
            }
        }
        old.sort_unstable();
        cached.sort_unstable();
        eprintln!(
            "exact state auth sessions={count} iterations=200 paired_rounds=12 old_median_ns={} cached_median_ns={} old_samples_ns={old:?} cached_samples_ns={cached:?}",
            old[6], cached[6]
        );
    }
}

struct TestEnv(Vec<(&'static str, Option<std::ffi::OsString>)>);

impl TestEnv {
    fn set(values: &[(&'static str, &std::ffi::OsStr)]) -> Self {
        Self(
            values
                .iter()
                .map(|(name, value)| {
                    let previous = jcode_env::var_os(name);
                    crate::env::set_var(name, value);
                    (*name, previous)
                })
                .collect(),
        )
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        for (name, value) in &self.0 {
            if let Some(value) = value {
                crate::env::set_var(name, value);
            } else {
                crate::env::remove_var(name);
            }
        }
    }
}

async fn mock_listing(status: &str, body: &str) -> (String, tokio::task::JoinHandle<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let count = socket.read(&mut buffer).await.unwrap();
            assert_ne!(count, 0);
            request.extend_from_slice(&buffer[..count]);
        }
        socket.write_all(response.as_bytes()).await.unwrap();
        String::from_utf8(request).unwrap()
    });
    (base, task)
}

#[tokio::test]
async fn cloud_session_listing_rejects_http_and_schema_errors() {
    for (status, body) in [
        ("401 Unauthorized", "{\"sessions\":[]}"),
        ("200 OK", "not json"),
        ("200 OK", "{}"),
        ("200 OK", "{\"sessions\":[{\"source\":\"cloud\"}]}"),
        ("200 OK", "{\"sessions\":[{\"session_id\":\"s1\"}]}"),
    ] {
        let (base, request) = mock_listing(status, body).await;
        assert!(
            list_cloud_sessions_with_endpoint(&reqwest::Client::new(), &base, "key")
                .await
                .is_err()
        );
        request.await.unwrap();
    }
    let (base, request) = mock_listing("200 OK", "{\"sessions\":[]}").await;
    assert!(
        list_cloud_sessions_with_endpoint(&reqwest::Client::new(), &base, "key")
            .await
            .unwrap()
            .is_empty()
    );
    request.await.unwrap();
}

fn msg(role: Role, content: Vec<ContentBlock>) -> StoredMessage {
    StoredMessage {
        id: "m".into(),
        role,
        content: content.into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }
}

async fn sync_and_capture(
    client: &reqwest::Client,
    listener: &tokio::net::TcpListener,
) -> (SyncReport, serde_json::Value) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let receive = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        let body = loop {
            let count = socket.read(&mut buffer).await.unwrap();
            assert_ne!(count, 0);
            bytes.extend_from_slice(&buffer[..count]);
            if let Some(index) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                let start = index + 4;
                let header = String::from_utf8_lossy(&bytes[..index]);
                let length: usize = header
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|value| value.trim().parse().unwrap())
                    })
                    .unwrap();
                if bytes.len() >= start + length {
                    break serde_json::from_slice::<serde_json::Value>(
                        &bytes[start..start + length],
                    )
                    .unwrap();
                }
            }
        };
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .await
            .unwrap();
        body
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        let (report, body) = tokio::join!(sync_once(client), receive);
        (report.unwrap(), body)
    })
    .await
    .unwrap()
}

#[test]
fn phone_message_opt_out_survives_sync_saves_and_disable() {
    let _lock = storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = TestEnv::set(&[("JCODE_HOME", home.path().as_os_str())]);
    save_state(&MobileSyncState {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    assert!(!uncached_mobile_state().phone_messages_off);
    let stale = uncached_mobile_state();

    assert!(set_phone_messages_off(true).unwrap().phone_messages_off);
    // A writer holding an older read must not turn messages back on.
    save_state(&stale).unwrap();
    assert!(uncached_mobile_state().phone_messages_off);
    assert!(uncached_mobile_state().enabled);
    save_state(&MobileSyncState::default()).unwrap();
    assert!(uncached_mobile_state().phone_messages_off);

    assert!(!set_phone_messages_off(false).unwrap().phone_messages_off);
    assert!(!uncached_mobile_state().phone_messages_off);
}

fn text_block(text: String) -> ContentBlock {
    ContentBlock::Text {
        text,
        cache_control: None,
    }
}

fn result_block(content: String) -> ContentBlock {
    ContentBlock::ToolResult {
        tool_use_id: "t".into(),
        content,
        is_error: None,
    }
}

#[path = "mobile_sync_tests_additional_tests.rs"]
mod additional_benchmark_unchanged_reconciliation;

#[test]
fn auto_enable_respects_explicit_and_legacy_opt_out() {
    let fresh = MobileSyncState::default();
    assert!(
        !user_opted_out(&fresh),
        "a never-configured install may auto-enable"
    );
    let explicit = MobileSyncState {
        opted_out: true,
        ..Default::default()
    };
    assert!(user_opted_out(&explicit));
    // Legacy `jcode mobile disable` wrote a default state after an enable.
    let legacy = MobileSyncState {
        generation: 2,
        ..Default::default()
    };
    assert!(user_opted_out(&legacy));
    let on = MobileSyncState {
        enabled: true,
        opted_out: true,
        generation: 3,
        ..Default::default()
    };
    assert!(!user_opted_out(&on));
}
