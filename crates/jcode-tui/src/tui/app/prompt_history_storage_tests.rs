// Purpose: Exercise interrupted backfill, backup recovery and byte limits in temporary journals.
// Invariants: Prefer an existing primary and preserve submission order on retry after partial failure.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/prompt_history_storage_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
//! keep prompt journal recovery, backfill order and encoded-byte bounds durable.
use super::*;
use crossterm::event::{KeyCode, KeyModifiers};

#[cfg(unix)]
#[test]
fn prompt_history_partial_backfill_failure_preserves_order_on_retry() {
    const CHILD_PATH: &str = "JCODE_PARTIAL_BACKFILL_TEST_PATH";
    let a = "A".repeat(128);
    let b = "B".repeat(128);
    let older = "older".repeat(340);
    let snapshot = vec![older, "missing middle".repeat(40), a.clone(), b.clone()];
    if let Some(path) = jcode_env::var_os(CHILD_PATH) {
        assert!(append_snapshot_locked(Path::new(&path), &snapshot).is_none());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("partial.jsonl");
    append_to_path(&path, &a);
    append_to_path(&path, &b);
    let original = std::fs::read(&path).unwrap();
    let child = jcode_env::command("bash")
        .args(["--noprofile", "--norc", "-c",
            "trap '' XFSZ; ulimit -f 2 || exit; exec \"$@\"", "backfill-test"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "tui::app::prompt_history::storage::tests::prompt_history_partial_backfill_failure_preserves_order_on_retry", "--nocapture"])
        .env_remove("POSIXLY_CORRECT")
        .env(CHILD_PATH, &path)
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
    let after_failure = std::fs::read(&path).unwrap();
    let retried = append_snapshot_locked(&path, &snapshot).unwrap().1;
    assert_eq!(retried, snapshot, "retry changed saved prompt order");
    assert_eq!(
        after_failure, original,
        "failed write changed the last good journal"
    );
    assert_eq!(load_from_path(&path), snapshot);
    let mut app = super::super::super::tests::create_test_app();
    app.session.id = "partial".into();
    app.prompt_history_scope.persistence_test_path = Some(path.clone());
    app.handle_key(KeyCode::Up, KeyModifiers::NONE).unwrap();
    assert_eq!(app.input, b);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn prompt_history_recovers_backup_for_missing_primary_recall() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.jsonl");
    append_to_path(&path, "older prompt");
    append_to_path(&path, "newer prompt");
    std::fs::rename(&path, path.with_extension("bak")).unwrap();
    assert_eq!(load_from_path(&path), ["older prompt", "newer prompt"]);
}

#[test]
fn prompt_history_recovers_backup_before_appending_or_backfilling() {
    for backfill in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.jsonl");
        append_to_path(&path, "older prompt");
        append_to_path(&path, "newer prompt");
        std::fs::rename(&path, path.with_extension("bak")).unwrap();
        if backfill {
            assert_eq!(
                append_snapshot_locked(&path, &["historical prompt".into()])
                    .unwrap()
                    .1,
                ["historical prompt", "older prompt", "newer prompt"]
            );
        } else {
            append_to_path(&path, "latest prompt");
            assert_eq!(
                load_from_path(&path),
                ["older prompt", "newer prompt", "latest prompt"]
            );
        }
        assert!(path.is_file());
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("older prompt")
        );
    }
}

#[test]
fn prompt_history_primary_wins_over_backup_and_first_write_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.jsonl");
    assert!(load_from_path(&path).is_empty());
    append_to_path(&path, "primary prompt");
    std::fs::write(path.with_extension("bak"), "\"stale backup\"\n").unwrap();
    assert_eq!(load_from_path(&path), ["primary prompt"]);
    append_to_path(&path, "latest prompt");
    assert_eq!(load_from_path(&path), ["primary prompt", "latest prompt"]);
    std::fs::write(&path, "").unwrap();
    assert!(load_from_path(&path).is_empty());
    append_to_path(&path, "after clear");
    assert_eq!(load_from_path(&path), ["after clear"]);
}

#[test]
fn prompt_history_atomic_backfill_keeps_encoded_byte_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("escaped.jsonl");
    let older = "\\".repeat(MAX_PERSISTED_BYTES / 4);
    let newest = "\"".repeat(MAX_PERSISTED_BYTES / 4);
    drop(append_snapshot_locked(&path, &[older, newest.clone()]).unwrap());
    let bytes = std::fs::metadata(&path).unwrap().len();
    assert!(
        bytes <= MAX_PERSISTED_BYTES as u64,
        "journal uses {bytes} bytes"
    );
    assert_eq!(
        bytes,
        serde_json::to_string(&newest).unwrap().len() as u64 + 1
    );
    assert_eq!(load_from_path(&path), [newest]);
}
