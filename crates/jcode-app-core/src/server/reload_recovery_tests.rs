// Purpose: Check safe record paths, intent replacement, matching delivery and stale record removal.
// Invariants: Isolate runtime storage and distinguish expired or malformed files from valid pending work.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

struct IsolatedHome {
    prev_home: Option<std::ffi::OsString>,
    _temp: tempfile::TempDir,
}

impl IsolatedHome {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("jcode home");
        let prev_home = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", temp.path());
        Self {
            prev_home,
            _temp: temp,
        }
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        if let Some(prev) = self.prev_home.take() {
            crate::env::set_var("JCODE_HOME", prev);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

fn directive(message: &str) -> ReloadRecoveryDirective {
    ReloadRecoveryDirective {
        reconnect_notice: Some("reconnected".to_string()),
        continuation_message: message.to_string(),
    }
}

#[test]
fn sanitize_session_id_strips_path_traversal_and_separators() {
    // A malicious or merely unusual session id must never be able to escape
    // the recovery directory or collide with sibling paths.
    assert_eq!(sanitize_session_id("../../etc/passwd"), "______etc_passwd");
    assert_eq!(sanitize_session_id("a/b\\c"), "a_b_c");
    assert_eq!(sanitize_session_id("sess.with space"), "sess_with_space");
    // Already-safe ids are preserved verbatim.
    assert_eq!(sanitize_session_id("session-abc_123"), "session-abc_123");
}

#[test]
fn path_for_session_stays_inside_recovery_dir() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();

    let dir = recovery_dir()?;
    let evil = path_for_session("../../escape")?;
    assert!(
        evil.starts_with(&dir),
        "traversal session id escaped recovery dir: {} not under {}",
        evil.display(),
        dir.display()
    );
    assert_eq!(
        evil.file_name().and_then(|n| n.to_str()),
        Some("______escape.json")
    );
    Ok(())
}

#[test]
fn persist_then_peek_roundtrips_record() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();

    let session_id = "session-roundtrip";
    persist_intent(
        "reload-roundtrip",
        session_id,
        ReloadRecoveryRole::Headless,
        directive("resume the headless task"),
        "headless test",
    )?;

    let record = peek_for_session(session_id)?.expect("record should exist");
    assert_eq!(record.reload_id, "reload-roundtrip");
    assert_eq!(record.session_id, session_id);
    assert_eq!(record.role, ReloadRecoveryRole::Headless);
    assert_eq!(record.status, ReloadRecoveryStatus::Pending);
    assert_eq!(
        record.directive.continuation_message,
        "resume the headless task"
    );
    assert!(record.delivered_at.is_none());
    assert!(has_pending_for_session(session_id));
    Ok(())
}

#[test]
fn peek_for_missing_session_is_none() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    assert!(peek_for_session("never-persisted")?.is_none());
    assert!(!has_pending_for_session("never-persisted"));
    assert!(pending_directive_for_session("never-persisted")?.is_none());
    Ok(())
}

#[test]
fn pending_directive_does_not_consume_intent() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();

    let session_id = "session-non-consuming";
    persist_intent(
        "reload-non-consuming",
        session_id,
        ReloadRecoveryRole::InterruptedPeer,
        directive("continue please"),
        "peek test",
    )?;

    // Reading the directive (for History payloads) must leave the durable
    // intent pending so a lost frame can be retried after reconnect.
    for _ in 0..3 {
        let directive = pending_directive_for_session(session_id)?.expect("directive present");
        assert_eq!(directive.continuation_message, "continue please");
        assert!(has_pending_for_session(session_id));
    }
    Ok(())
}

#[test]
fn mark_delivered_is_idempotent_and_matches_exact_continuation() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();

    let session_id = "session-deliver";
    let continuation = "exact continuation body";
    persist_intent(
        "reload-deliver",
        session_id,
        ReloadRecoveryRole::Initiator,
        directive(continuation),
        "delivery test",
    )?;

    // A non-matching continuation must not consume the intent.
    assert!(!mark_delivered_if_matching_continuation(
        session_id,
        "some other message",
        "server-a",
    )?);
    assert!(
        has_pending_for_session(session_id),
        "mismatched continuation must leave intent pending"
    );

    // The exact continuation consumes it exactly once.
    assert!(mark_delivered_if_matching_continuation(
        session_id,
        continuation,
        "server-a",
    )?);
    assert!(!has_pending_for_session(session_id));

    // Re-delivery is a no-op (idempotent) even with the right body.
    assert!(!mark_delivered_if_matching_continuation(
        session_id,
        continuation,
        "server-b",
    )?);

    // Keep a tombstone so stale History continuations can be rejected.
    assert_eq!(
        peek_for_session(session_id)?.unwrap().status,
        ReloadRecoveryStatus::Delivered
    );
    assert!(is_delivered_continuation(session_id, continuation)?);
    assert!(!is_delivered_continuation(session_id, "ordinary reminder")?);
    Ok(())
}

#[test]
fn garbage_collection_removes_delivered_and_stale_records() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let now = SystemTime::now();
    let old = chrono::Utc::now() - chrono::Duration::days(8);

    let records = [
        ReloadRecoveryRecord {
            reload_id: "reload-delivered".to_string(),
            session_id: "session-delivered".to_string(),
            role: ReloadRecoveryRole::Initiator,
            status: ReloadRecoveryStatus::Delivered,
            directive: directive("done"),
            reason: "delivered".to_string(),
            created_at: chrono::Utc::now().to_rfc3339(),
            delivered_at: Some(chrono::Utc::now().to_rfc3339()),
        },
        ReloadRecoveryRecord {
            reload_id: "reload-stale".to_string(),
            session_id: "session-stale".to_string(),
            role: ReloadRecoveryRole::InterruptedPeer,
            status: ReloadRecoveryStatus::Pending,
            directive: directive("too late"),
            reason: "stale".to_string(),
            created_at: old.to_rfc3339(),
            delivered_at: None,
        },
        ReloadRecoveryRecord {
            reload_id: "reload-fresh".to_string(),
            session_id: "session-fresh".to_string(),
            role: ReloadRecoveryRole::Headless,
            status: ReloadRecoveryStatus::Pending,
            directive: directive("continue"),
            reason: "fresh".to_string(),
            created_at: chrono::Utc::now().to_rfc3339(),
            delivered_at: None,
        },
    ];
    for record in &records {
        crate::storage::write_json(&path_for_session(&record.session_id)?, record)?;
    }
    // Ensure backup artifacts are collected with their primary record.
    std::fs::write(
        path_for_session("session-delivered")?.with_extension("bak"),
        b"old backup",
    )?;

    let stats = collect_garbage_at(now)?;
    assert_eq!(stats.removed, 2);
    assert_eq!(stats.retained, 1);
    assert_eq!(stats.errors, 0);
    assert!(peek_for_session("session-delivered")?.is_none());
    assert!(peek_for_session("session-stale")?.is_none());
    assert!(peek_for_session("session-fresh")?.is_some());
    assert!(
        !path_for_session("session-delivered")?
            .with_extension("bak")
            .exists()
    );
    Ok(())
}

#[test]
fn garbage_collection_uses_file_age_for_malformed_and_orphaned_records() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let malformed = ReloadRecoveryRecord {
        reload_id: "reload-malformed-time".to_string(),
        session_id: "session-malformed-time".to_string(),
        role: ReloadRecoveryRole::Headless,
        status: ReloadRecoveryStatus::Pending,
        directive: directive("continue"),
        reason: "invalid timestamp".to_string(),
        created_at: "not-an-rfc3339-timestamp".to_string(),
        delivered_at: None,
    };
    crate::storage::write_json(&path_for_session(&malformed.session_id)?, &malformed)?;

    let orphan_backup = path_for_session("orphan")?.with_extension("bak");
    std::fs::write(&orphan_backup, b"orphaned backup")?;
    let corrupt_record = path_for_session("corrupt")?;
    std::fs::write(&corrupt_record, b"not json")?;

    let future = SystemTime::now() + PENDING_RECORD_MAX_AGE + Duration::from_secs(1);
    let stats = collect_garbage_at(future)?;
    assert_eq!(stats.removed, 3);
    assert_eq!(stats.retained, 0);
    assert_eq!(stats.errors, 0);
    assert!(peek_for_session(&malformed.session_id)?.is_none());
    assert!(!orphan_backup.exists());
    assert!(!corrupt_record.exists());
    Ok(())
}

#[test]
fn mark_delivered_for_missing_session_is_false() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    assert!(!mark_delivered_if_matching_continuation(
        "missing-session",
        "anything",
        "server",
    )?);
    Ok(())
}

#[test]
fn persist_intent_overwrites_prior_record_for_same_session() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();

    let session_id = "session-overwrite";
    persist_intent(
        "reload-old",
        session_id,
        ReloadRecoveryRole::InterruptedPeer,
        directive("old continuation"),
        "first",
    )?;
    persist_intent(
        "reload-new",
        session_id,
        ReloadRecoveryRole::Headless,
        directive("new continuation"),
        "second",
    )?;

    let record = peek_for_session(session_id)?.expect("record should exist");
    assert_eq!(record.reload_id, "reload-new");
    assert_eq!(record.role, ReloadRecoveryRole::Headless);
    assert_eq!(record.directive.continuation_message, "new continuation");
    assert_eq!(record.status, ReloadRecoveryStatus::Pending);
    Ok(())
}

#[test]
fn accepted_message_settles_a_shutdown_intent_once() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let continuation = "continue the cut turn";
    let cut = |session_id: &str| {
        persist_intent(
            "shutdown-1",
            session_id,
            ReloadRecoveryRole::InterruptedPeer,
            directive(continuation),
            shutdown::SHUTDOWN_REASON,
        )
    };

    // The continuation delivers it, and a replay is then recognised.
    cut("continued")?;
    shutdown::settle_on_accepted_message("continued", Some(continuation), "test")?;
    assert_eq!(
        peek_for_session("continued")?.unwrap().status,
        ReloadRecoveryStatus::Delivered
    );
    assert!(is_delivered_continuation("continued", continuation)?);
    shutdown::settle_on_accepted_message("continued", None, "test")?;
    assert!(
        is_delivered_continuation("continued", continuation)?,
        "a later prompt must not reopen the delivered continuation"
    );

    // Any other accepted message retires it: the client moved on. The
    // continuation of a History already in flight then counts as a replay.
    for reminder in [None, Some("another reminder")] {
        cut("moved-on")?;
        shutdown::settle_on_accepted_message("moved-on", reminder, "test")?;
        assert!(!has_pending_for_session("moved-on"), "{reminder:?}");
        assert!(is_delivered_continuation("moved-on", continuation)?);
    }

    // A reload intent keeps its own delivery rules.
    persist_intent(
        "reload-1",
        "reloaded",
        ReloadRecoveryRole::InterruptedPeer,
        directive(continuation),
        "reload",
    )?;
    shutdown::settle_on_accepted_message("reloaded", None, "test")?;
    shutdown::retire_on_replaced_transcript("reloaded");
    assert!(has_pending_for_session("reloaded"));
    Ok(())
}
