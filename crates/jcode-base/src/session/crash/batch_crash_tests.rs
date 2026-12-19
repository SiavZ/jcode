// Purpose: Verify crash group metadata and the distinction between idle exits and interrupted streams.
// Invariants: Only the matching session streaming marker counts as an interrupted turn.
// Outbound module/file tree:
// crates/jcode-base/src/session/crash/batch_crash_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
// ├── crates/jcode-base/src/session/crash/scan.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-base/src/session/crash/batch_crash_tests.rs
// ├── crates/jcode-base/src/session/crash.rs
// └── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
use super::*;

struct HomeGuard(Option<std::ffi::OsString>);

impl HomeGuard {
    fn set(path: &std::path::Path) -> Self {
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", path);
        Self(previous)
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.0 {
            crate::env::set_var("JCODE_HOME", previous);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

#[test]
fn test_crashed_sessions_info_struct() {
    let info = CrashedSessionsInfo {
        session_ids: vec!["session_test_1".to_string(), "session_test_2".to_string()],
        display_names: vec!["fox".to_string(), "oak".to_string()],
        most_recent_crash: Utc::now(),
        omitted_crashed_count: 0,
    };
    assert_eq!(info.session_ids.len(), 2);
    assert_eq!(info.display_names.len(), 2);
    assert_eq!(info.display_names[0], "fox");
}

#[test]
fn idle_dead_pid_without_streaming_marker_is_not_a_crash() {
    // Upstream #988 extended to the PID detector: a dead owner PID with
    // no leftover streaming marker means the session was idle — ordinary
    // close, not crash. Daemon restarts must not stamp idle sessions.
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());

    let dir = storage::streaming_pids_dir().expect("streaming dir");
    std::fs::create_dir_all(&dir).expect("marker dir");
    assert!(
        !had_streaming_marker("session_idle_1"),
        "no marker file means idle"
    );

    crate::env::remove_var("JCODE_HOME");
}

#[test]
fn leftover_streaming_marker_means_interrupted() {
    // A marker file left behind (StreamingGuard clears it on every
    // orderly exit) proves the owner died mid-turn — genuine crash.
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());

    let dir = storage::streaming_pids_dir().expect("streaming dir");
    std::fs::create_dir_all(&dir).expect("marker dir");
    std::fs::write(dir.join("session_midturn_1"), "999999").expect("marker");
    assert!(
        had_streaming_marker("session_midturn_1"),
        "leftover marker means interrupted"
    );
    assert!(
        !had_streaming_marker("session_other_1"),
        "other sessions unaffected"
    );

    crate::env::remove_var("JCODE_HOME");
}

mod resume;
