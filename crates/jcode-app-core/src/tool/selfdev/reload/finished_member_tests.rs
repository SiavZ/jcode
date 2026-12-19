// Purpose: Check that the reload background note drops awaits whose members all finished or no longer exist.
// Invariants: Closed, crashed and errored sessions count as finished while active, reloaded, compacted and rate-limited sessions do not.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/reload/finished_member_tests.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::{persisted_background_tasks_note, session_status_is_finished};
use crate::session::{Session, SessionStatus};

#[test]
fn reload_note_skips_awaits_whose_members_all_finished() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let previous_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    let dir = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());

    let boss = "session_boss_1700000000_aa";
    let save_member = |id: &str, closed: bool| {
        let mut session = Session::create_with_id(id.to_string(), None, None);
        if closed {
            session.mark_closed();
        }
        session.save_prepared().unwrap();
    };
    save_member("session_done_1700000000_bb", true);
    save_member("session_live_1700000000_cc", false);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let await_on = |key: &str, ids: &[&str]| {
        crate::server::save_await_state_for_tests(&crate::server::PersistedAwaitMembersState {
            key: key.to_string(),
            session_id: boss.to_string(),
            swarm_id: "swarm".to_string(),
            target_status: vec!["completed".to_string()],
            requested_ids: ids.iter().map(|s| s.to_string()).collect(),
            mode: None,
            created_at_unix_ms: now,
            deadline_unix_ms: now + 600_000,
            background: false,
            notify: true,
            wake: true,
            final_response: None,
        });
    };
    await_on("await_done_only", &["session_done_1700000000_bb"]);
    await_on(
        "await_gone_member",
        &["session_never_existed_1700000000_dd"],
    );
    await_on("await_live", &["session_live_1700000000_cc"]);

    let note = persisted_background_tasks_note(boss);
    assert!(
        note.contains("session_live_1700000000_cc"),
        "live await kept: {note}"
    );
    assert!(
        !note.contains("session_done_1700000000_bb"),
        "closed member dropped: {note}"
    );
    assert!(
        !note.contains("session_never_existed"),
        "missing member dropped: {note}"
    );

    for (key, value) in [
        ("JCODE_HOME", previous_home),
        ("JCODE_RUNTIME_DIR", previous_runtime),
    ] {
        match value {
            Some(value) => crate::env::set_var(key, value),
            None => crate::env::remove_var(key),
        }
    }
}

#[test]
fn closed_crashed_and_errored_members_are_finished() {
    assert!(session_status_is_finished(&SessionStatus::Closed));
    assert!(session_status_is_finished(&SessionStatus::Crashed {
        message: None
    }));
    assert!(session_status_is_finished(&SessionStatus::Error {
        message: "x".into()
    }));
    for live in [
        SessionStatus::Active,
        SessionStatus::Reloaded,
        SessionStatus::Compacted,
        SessionStatus::RateLimited,
    ] {
        assert!(!session_status_is_finished(&live), "{live:?}");
    }
}
