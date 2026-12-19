// Purpose: Check session counts, internal filtering, streaming guard cleanup and reload pruning.
// Invariants: Serialize home overrides and distinguish successful removals from permission failures without deleting another PID’s markers.
// Outbound module/file tree:
// crates/jcode-storage/src/active_pids/tests.rs
// ├── crates/jcode-core/src/env.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-sys/src/unix.rs
// └── external: tempfile [test]
use super::*;

/// Serialize tests that mutate `JCODE_HOME`.
fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    crate::test_jcode_home_lock()
}

#[test]
fn session_counts_counts_live_and_streaming_only() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("tempdir");
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    let live = std::process::id();
    // Pick a PID that is almost certainly dead.
    let dead = 999_999u32;

    // live + streaming
    register_active_pid("session_alpha", live);
    mark_streaming("session_alpha");
    // live + not streaming
    register_active_pid("session_beta", live);
    // dead session (should be ignored entirely)
    register_active_pid("session_gamma", dead);
    // live session whose streaming marker points at a dead pid (ignored for streaming)
    register_active_pid("session_delta", live);
    if let Some(dir) = streaming_pids_dir() {
        let _ = std::fs::write(dir.join("session_delta"), dead.to_string());
    }

    let mut streaming_ids = streaming_session_ids();
    streaming_ids.sort();
    assert_eq!(streaming_ids, vec!["session_alpha".to_string()]);

    let counts = session_counts();
    assert_eq!(counts.total, 3, "three live sessions expected");
    assert_eq!(
        counts.streaming, 1,
        "only one live streaming session expected"
    );

    // Per-session presence reports the same view, keyed by session.
    let sessions = session_presence();
    assert_eq!(sessions.len(), 3);
    let by_id = |id: &str| {
        sessions
            .iter()
            .find(|s| s.session_id == id)
            .unwrap_or_else(|| panic!("{id} should be present"))
    };
    assert!(by_id("session_alpha").streaming);
    assert!(!by_id("session_beta").streaming);
    assert!(!by_id("session_delta").streaming);
    assert_eq!(by_id("session_alpha").pid, live);
    assert!(!sessions.iter().any(|s| s.session_id == "session_gamma"));

    // Clearing the streaming marker drops the streaming count.
    unmark_streaming("session_alpha");
    assert_eq!(session_counts().streaming, 0);

    // Unregistering also clears any leftover streaming marker.
    register_active_pid("session_epsilon", live);
    mark_streaming("session_epsilon");
    assert_eq!(session_counts().streaming, 1);
    unregister_active_pid("session_epsilon");
    assert_eq!(session_counts().streaming, 0);

    jcode_core::env::remove_var("JCODE_HOME");
}

#[test]
fn streaming_guard_marks_and_clears_on_drop() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("tempdir");
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    register_active_pid("session_guard", std::process::id());
    assert_eq!(session_counts().streaming, 0);
    {
        let _streaming = StreamingGuard::new("session_guard");
        assert_eq!(session_counts().streaming, 1);
    }
    assert_eq!(session_counts().streaming, 0);

    jcode_core::env::remove_var("JCODE_HOME");
}

/// Issue #508: internal (debug/child) sessions stay in the raw registry
/// but are excluded from user-facing presence and counts.
#[test]
fn user_session_counts_exclude_internal_sessions() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("tempdir");
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    let live = std::process::id();
    register_active_pid("session_user", live);
    register_active_pid("session_worker", live);
    set_session_internal("session_worker", true);
    mark_streaming("session_worker");

    assert!(session_is_internal("session_worker"));
    assert!(!session_is_internal("session_user"));

    // Raw view keeps everything (lifecycle/crash detection needs it).
    assert_eq!(session_counts().total, 2);
    assert_eq!(session_counts().streaming, 1);

    // User-facing view hides the internal worker.
    let user_counts = user_session_counts();
    assert_eq!(user_counts.total, 1);
    assert_eq!(user_counts.streaming, 0);
    let user_sessions = user_session_presence();
    assert_eq!(user_sessions.len(), 1);
    assert_eq!(user_sessions[0].session_id, "session_user");

    // Unflagging restores visibility; unregistering clears the flag file.
    set_session_internal("session_worker", false);
    assert_eq!(user_session_counts().total, 2);
    set_session_internal("session_worker", true);
    unregister_active_pid("session_worker");
    assert!(!session_is_internal("session_worker"));

    jcode_core::env::remove_var("JCODE_HOME");
}

/// Regression for stale markers left by an exec-based reload: markers that
/// claim our own PID are reaped, others are left for crash recovery, and
/// companion streaming/internal markers go with the pruned session.
#[test]
fn prune_active_pids_owned_by_removes_only_that_pid_and_companions() {
    let _guard = lock_env();
    let temp = tempfile::tempdir().expect("tempdir");
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    let me = std::process::id();
    let other = 999_999u32;
    register_active_pid("session_mine", me);
    register_active_pid("session_theirs", other);
    mark_streaming("session_mine");
    set_session_internal("session_mine", true);

    assert_eq!(
        prune_active_pids_owned_by(me),
        (1, 0),
        "only our own marker"
    );
    let ids = active_session_ids();
    assert!(!ids.contains(&"session_mine".to_string()));
    assert!(ids.contains(&"session_theirs".to_string()));

    // Pruning a session clears its companion markers too.
    assert!(!session_is_internal("session_mine"));
    if let Some(dir) = streaming_pids_dir() {
        assert!(!dir.join("session_mine").exists());
    }

    // Idempotent: nothing left to prune on a second pass.
    assert_eq!(prune_active_pids_owned_by(me), (0, 0));

    jcode_core::env::remove_var("JCODE_HOME");
}

/// A marker that cannot be unlinked must not be reported as pruned, since
/// `unregister_active_pid` swallows filesystem errors.
#[cfg(unix)]
#[test]
fn prune_counts_only_successful_deletions() {
    use std::os::unix::fs::PermissionsExt;

    let _guard = lock_env();
    // Root ignores the directory write bit, so unlink would succeed anyway.
    if jcode_sys::geteuid() == 0 {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    let me = std::process::id();
    register_active_pid("session_mine", me);

    let dir = active_pids_dir().expect("active_pids dir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
        .expect("make markers undeletable");

    // A failed unlink is reported as failed, not as a prune.
    assert_eq!(prune_active_pids_owned_by(me), (0, 1));
    assert!(active_session_ids().contains(&"session_mine".to_string()));

    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))
        .expect("restore write access");
    assert_eq!(prune_active_pids_owned_by(me), (1, 0));

    jcode_core::env::remove_var("JCODE_HOME");
}
