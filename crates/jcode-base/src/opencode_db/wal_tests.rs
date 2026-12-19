// Purpose: Exercise read-only database and import paths with missing shared memory or checkpointed journals.
// Invariants: Refuse an unsafe snapshot without changing owner files or saving a partial imported session.
// Outbound module/file tree:
// crates/jcode-base/src/opencode_db/wal_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-base/src/opencode_db_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: rusqlite [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn opencode_db_opens_wal_db_without_shm() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = fixture_path(&dir);
    {
        let f = fixture::standard(&path);
        f.0.pragma_update(None, "journal_mode", "WAL").unwrap();
    }
    let shm = dir.path().join("opencode.db-shm");
    let _ = std::fs::remove_file(&shm);
    let _ = std::fs::remove_file(dir.path().join("opencode.db-wal"));
    assert!(!shm.exists());
    let sessions = list_sessions(&path, 50).unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(!shm.exists(), "reader must not create -shm");
}

// Copy only a checkpointed main file and its subsequently committed WAL.
// The detached owner directory has no live connection and deliberately no SHM.
fn committed_wal_without_shm(dir: &tempfile::TempDir) -> PathBuf {
    let source = dir.path().join("writer.db");
    let f = fixture::Fixture::create(&source);
    f.0.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    f.0.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    f.0.execute_batch("BEGIN;").unwrap();
    f.session("ses_wal", None, "WAL task", "/tmp/c", "p", "m", 3000, None)
        .message("ses_wal", "msg_wal", "user", 100)
        .text("ses_wal", "msg_wal", "prt_wal", "committed WAL text");
    f.0.execute_batch("COMMIT;").unwrap();
    let owner = dir.path().join("owner %?# 日本語");
    std::fs::create_dir(&owner).unwrap();
    let path = owner.join(DB_FILE_NAME);
    std::fs::copy(&source, &path).unwrap();
    std::fs::copy(
        dir.path().join("writer.db-wal"),
        owner.join("opencode.db-wal"),
    )
    .unwrap();
    assert!(
        std::fs::metadata(owner.join("opencode.db-wal"))
            .unwrap()
            .len()
            > 0
    );
    assert!(!owner.join("opencode.db-shm").exists());
    // Baseline witness: the old immutable path succeeds but silently loses data.
    let stale = Connection::open_with_flags(
        format!("file:{}?mode=ro&immutable=1", uri_escape(&path)),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .unwrap();
    assert_eq!(
        stale
            .query_row("SELECT COUNT(*) FROM session", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        stale
            .query_row("SELECT COUNT(*) FROM message", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    path
}

fn owner_files(path: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (entry.file_name(), std::fs::read(entry.path()).unwrap())
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

#[test]
fn opencode_db_public_readers_reject_committed_wal_without_shm() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = committed_wal_without_shm(&dir);
    let errors = [
        list_sessions(&path, 50).unwrap_err(),
        load_session(&path, "ses_wal").unwrap_err(),
        load_messages(&path, "ses_wal", None).unwrap_err(),
        load_search_messages(&path, "ses_wal", true).unwrap_err(),
        sessions_matching_terms(&path, &["ses_wal".into()], &["committed".into()], 1, false)
            .unwrap_err(),
    ];
    for error in errors {
        assert!(
            error
                .to_string()
                .contains("nonempty WAL prevents immutable reading"),
            "{error}"
        );
    }
}

#[test]
fn opencode_db_rejected_wal_read_leaves_owner_files_unchanged() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = committed_wal_without_shm(&dir);
    let before = owner_files(&path);
    let _ = list_sessions(&path, 50);
    let _ = load_session(&path, "ses_wal");
    let _ = load_messages(&path, "ses_wal", None);
    assert_eq!(owner_files(&path), before);
}

#[test]
fn opencode_db_checkpointed_wal_accepts_empty_sidecar_with_escaped_unicode_path() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("opencode %?# 日本語.db");
    let f = fixture::standard(&path);
    f.0.pragma_update(None, "journal_mode", "WAL").unwrap();
    drop(f);
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    std::fs::write(Path::new(&wal), []).unwrap();
    let before = owner_files(&path);
    assert_eq!(list_sessions(&path, 50).unwrap().len(), 2);
    assert_eq!(load_messages(&path, "ses_main", None).unwrap().len(), 2);
    assert_eq!(owner_files(&path), before);
}

#[test]
fn opencode_db_public_importers_propagate_committed_wal_error_without_saving() {
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::TempDir::new().unwrap();
    struct HomeGuard(Option<std::ffi::OsString>);
    impl Drop for HomeGuard {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
        }
    }
    let _home = HomeGuard(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", dir.path());
    let snapshot = committed_wal_without_shm(&dir);
    let path = db_path().unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(&snapshot, &path).unwrap();
    std::fs::copy(
        snapshot.parent().unwrap().join("opencode.db-wal"),
        path.parent().unwrap().join("opencode.db-wal"),
    )
    .unwrap();
    let before = owner_files(&path);

    for error in [
        crate::import::import_opencode_session("ses_wal").unwrap_err(),
        crate::import::import_external_resume_id("ses_wal").unwrap_err(),
    ] {
        assert!(
            error
                .to_string()
                .contains("nonempty WAL prevents immutable reading"),
            "{error}"
        );
    }
    assert_eq!(owner_files(&path), before);
    assert!(crate::session::Session::load("imported_opencode_ses_wal").is_err());
}
