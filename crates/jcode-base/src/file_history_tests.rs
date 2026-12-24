// Purpose: Provide isolated session fixtures and verify byte restoration, legacy history and live conflict detection.
// Invariants: Return the original home on drop and refuse external edits and symlinks before replacing any target.
// Outbound module/file tree:
// crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/attributes.rs
// ├── crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_assistant_tests.rs
// ├── crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/file_history_tests/attributes.rs
// ├── crates/jcode-base/src/file_history_tests/permissions.rs
// ├── crates/jcode-base/src/file_history_tests/recovery.rs
// ├── crates/jcode-base/src/file_history_tests/stalls.rs
// ├── crates/jcode-base/src/file_history_tests/transcript.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: libc [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history_acl_tests.rs
// ├── crates/jcode-base/src/file_history_assistant_tests.rs
// ├── crates/jcode-base/src/file_history_link_count.rs
// ├── crates/jcode-base/src/file_history_listing_tests.rs
// ├── crates/jcode-base/src/file_history_tests/attributes.rs
// ├── crates/jcode-base/src/file_history_tests/permissions.rs
// ├── crates/jcode-base/src/file_history_tests/recovery.rs
// ├── crates/jcode-base/src/file_history_tests/transcript.rs
// └── crates/jcode-base/src/file_history_windows_owner_tests.rs
use super::*;
use crate::message::{ContentBlock, Role};
use jcode_session_types::RewindMode;

#[path = "file_history_assistant_tests.rs"]
mod assistant;

pub(super) struct TestHome {
    _dir: tempfile::TempDir,
    old: Option<std::ffi::OsString>,
}

impl Drop for TestHome {
    fn drop(&mut self) {
        if let Some(old) = self.old.take() {
            crate::env::set_var("JCODE_HOME", old);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

pub(super) fn fixture() -> (TestHome, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let old = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    (TestHome { _dir: home, old }, work)
}

#[test]
fn raw_bytes_create_edit_delete_resume_and_repeated_restore() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("binary");
    let first = checkpoint("s", 2, "first").unwrap();
    mutate("s", &path, Some(&[0, 255, 3])).unwrap();
    let second = checkpoint("s", 5, "second").unwrap();
    mutate("s", &path, Some(b"changed")).unwrap();
    mutate("s", &path, None).unwrap();
    assert_eq!(checkpoints("s").unwrap().len(), 2);
    assert_eq!(restore("s", &second.id).unwrap(), 1);
    assert_eq!(fs::read(&path).unwrap(), [0, 255, 3]);
    assert_eq!(restore("s", &second.id).unwrap(), 0);
    restore("s", &first.id).unwrap();
    assert!(!path.exists());
    restore("s", &second.id).unwrap();
    assert_eq!(fs::read(&path).unwrap(), [0, 255, 3]);
}

#[test]
fn legacy_history_without_metadata_remains_restorable() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = fs::canonicalize(work.path()).unwrap().join("legacy");
    fs::write(&path, b"before").unwrap();
    let cp = checkpoint("legacy", 0, "edit").unwrap();
    mutate("legacy", &path, Some(b"after")).unwrap();
    let dir = directory("legacy").unwrap();
    let history_path = dir.join("history.json");
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(&history_path).unwrap()).unwrap();
    for state in json["expected"].as_object_mut().unwrap().values_mut() {
        state.as_object_mut().unwrap().remove("metadata");
    }
    for checkpoint in json["checkpoints"].as_array_mut().unwrap() {
        for state in checkpoint["before"].as_object_mut().unwrap().values_mut() {
            state.as_object_mut().unwrap().remove("metadata");
        }
    }
    crate::storage::write_json_secret(&history_path, &json).unwrap();
    let legacy = load(&dir).unwrap();
    let actual = state(&dir, &path).unwrap();
    let expected = &legacy.expected[&path];
    assert!(expected.matches(&actual));
    #[cfg(unix)]
    {
        assert_ne!(expected, &actual, "ordinary equality stays strict");
        assert!(!actual.matches(expected), "matching is directional");
    }
    // Metadata added since the old sidecar was written must survive rewind.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    write_xattrs(
        &path,
        &BTreeMap::from([(
            if cfg!(target_os = "macos") {
                "com.jcode.legacy"
            } else {
                "user.jcode-legacy"
            }
            .into(),
            b"live metadata".to_vec(),
        )]),
    )
    .unwrap();
    let live = state(&dir, &path).unwrap().metadata;
    let info = checkpoints("legacy").unwrap().remove(0);
    assert!(info.can_restore_files);
    assert_eq!(info.changed_file_count, 1);
    assert_eq!(restore("legacy", &cp.id).unwrap(), 1);
    assert_eq!(fs::read(&path).unwrap(), b"before");
    assert_eq!(state(&dir, &path).unwrap().metadata, live);
    assert_eq!(load(&dir).unwrap().expected[&path].metadata, live);
    assert_eq!(restore("legacy", &cp.id).unwrap(), 0);
    // Continuing tracked edits must not mark a legacy checkpoint as conflicted.
    mutate("legacy", &path, Some(b"next edit")).unwrap();
    assert!(checkpoints("legacy").unwrap()[0].can_restore_files);
    assert_eq!(restore("legacy", &cp.id).unwrap(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn failed_checkpointed_delete_preserves_contents_and_rewind() {
    use std::os::unix::fs::PermissionsExt;

    if jcode_sys::geteuid() == 0 {
        return;
    }
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("keep.txt");
    fs::write(&path, b"keep these bytes").unwrap();
    let cp = checkpoint("failed-delete", 0, "before deletion").unwrap();
    let permissions = fs::metadata(work.path()).unwrap().permissions();
    fs::set_permissions(work.path(), fs::Permissions::from_mode(0o555)).unwrap();

    let result = tracked_remove("failed-delete", &path).await;

    fs::set_permissions(work.path(), permissions).unwrap();
    assert!(result.is_err(), "deletion must report the permission error");
    assert_eq!(fs::read(&path).unwrap(), b"keep these bytes");
    assert!(checkpoints("failed-delete").unwrap()[0].can_restore_files);
    assert_eq!(restore("failed-delete", &cp.id).unwrap(), 0);
}

#[test]
fn external_changes_refuse_all_files_and_between_tool_writes() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let a = work.path().join("a");
    let b = work.path().join("b");
    fs::write(&a, b"dirty user baseline").unwrap();
    let cp = checkpoint("s", 0, "go").unwrap();
    mutate("s", &a, Some(b"tool")).unwrap();
    mutate("s", &b, Some(b"tool b")).unwrap();
    fs::write(&a, b"human").unwrap();
    assert!(restore("s", &cp.id).is_err());
    assert_eq!(fs::read(&b).unwrap(), b"tool b");
    mutate("s", &a, Some(b"next tool")).unwrap();
    assert!(restore("s", &cp.id).is_err());
    let fresh = checkpoint("s", 4, "fresh").unwrap();
    mutate("s", &a, Some(b"safe new tool")).unwrap();
    restore("s", &fresh.id).unwrap();
    assert_eq!(fs::read(&a).unwrap(), b"next tool");
}

#[test]
fn max_one_hundred_and_failed_capture_never_mutates() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    for i in 0..103 {
        checkpoint("s", i, "prompt").unwrap();
    }
    assert_eq!(checkpoints("s").unwrap().len(), MAX_CHECKPOINTS);
    let directory = work.path().join("directory");
    fs::create_dir(&directory).unwrap();
    assert!(mutate("s", &directory, Some(b"bad")).is_err());
    assert!(directory.is_dir());
}

pub(super) fn user(session: &mut crate::session::Session, prompt: &str) -> RewindCheckpoint {
    let cp = session.create_rewind_checkpoint(prompt).unwrap();
    let input_id = session.add_message(
        crate::message::Role::User,
        vec![crate::message::ContentBlock::Text {
            text: prompt.into(),
            cache_control: None,
        }],
    );
    session.bind_rewind_checkpoint(&cp.id, &input_id).unwrap();
    session.save().unwrap();
    cp
}

#[cfg(unix)]
#[tokio::test]
async fn live_preview_refuses_new_symlinks_without_overwriting_their_targets() {
    use std::os::unix::fs::symlink;
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("tracked");
    let outside = work.path().join("outside");
    fs::write(&path, b"original").unwrap();
    fs::write(&outside, b"unrelated human bytes").unwrap();
    let mut session = crate::session::Session::create(None, None);
    user(&mut session, "edit");
    mutate(&session.id, &path, Some(b"tool")).unwrap();
    fs::remove_file(&path).unwrap();
    symlink(&outside, &path).unwrap();
    let target = session.rewind_checkpoints().unwrap().remove(0);
    assert!(!target.can_restore_files);
    assert_eq!(target.changed_file_count, 1);
    assert!(
        session
            .rewind_checkpoint(&target.id, RewindMode::ConversationAndFiles)
            .await
            .is_err()
    );
    assert_eq!(session.messages.len(), 1);
    assert_eq!(fs::read(outside).unwrap(), b"unrelated human bytes");
}

#[tokio::test]
async fn live_disk_preview_does_not_capture_external_bytes_or_weaken_conflict_checks() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("tracked");
    fs::write(&path, b"original").unwrap();
    let mut session = crate::session::Session::create(None, None);
    user(&mut session, "edit");
    mutate(&session.id, &path, Some(b"tool")).unwrap();
    let target = session.rewind_checkpoints().unwrap().remove(0);
    assert_eq!(target.changed_file_count, 1);
    assert!(target.can_restore_files);
    let history_dir = directory(&session.id).unwrap();
    let saved = fs::read(history_dir.join("history.json")).unwrap();
    let blob_count = fs::read_dir(history_dir.join("blobs")).unwrap().count();
    fs::write(&path, b"original").unwrap();
    let observed = session.rewind_checkpoints().unwrap().remove(0);
    assert_eq!(observed.changed_file_count, 0);
    assert!(observed.can_restore_files);
    assert_eq!(fs::read(history_dir.join("history.json")).unwrap(), saved);
    assert_eq!(
        fs::read_dir(history_dir.join("blobs")).unwrap().count(),
        blob_count
    );
    assert_eq!(
        session
            .rewind_checkpoint(&target.id, RewindMode::FilesOnly)
            .await
            .unwrap()
            .restored_files,
        0
    );
    fs::write(&path, b"external").unwrap();
    let saved = fs::read(history_dir.join("history.json")).unwrap();
    let observed = session.rewind_checkpoints().unwrap().remove(0);
    assert_eq!(observed.changed_file_count, 1);
    assert!(!observed.can_restore_files);
    assert_eq!(fs::read(history_dir.join("history.json")).unwrap(), saved);
    let count = session.messages.len();
    assert!(
        session
            .rewind_checkpoint(&target.id, RewindMode::ConversationAndFiles)
            .await
            .is_err()
    );
    assert_eq!(session.messages.len(), count);
    assert_eq!(fs::read(path).unwrap(), b"external");
}

#[tokio::test]
async fn external_change_of_previously_unchanged_path_is_not_hidden_by_expected_state() {
    let _env = crate::storage::lock_test_env();
    let (_home, work) = fixture();
    let path = work.path().join("tracked");
    let mut session = crate::session::Session::create(None, None);
    user(&mut session, "create");
    mutate(&session.id, &path, Some(b"tool")).unwrap();
    user(&mut session, "no file edits");
    let target = session.rewind_checkpoints().unwrap().pop().unwrap();
    assert_eq!(target.changed_file_count, 0);
    fs::write(&path, b"human").unwrap();
    let current = session.rewind_checkpoints().unwrap().pop().unwrap();
    assert_eq!(current.changed_file_count, 1);
    assert!(!current.can_restore_files);
    assert!(
        session
            .rewind_checkpoint(&target.id, RewindMode::ConversationAndFiles)
            .await
            .is_err()
    );
    assert_eq!(session.messages.len(), 2);
    assert_eq!(fs::read(path).unwrap(), b"human");
}

#[path = "file_history_tests/attributes.rs"]
mod attributes;

#[path = "file_history_tests/recovery.rs"]
mod recovery;

#[cfg(unix)]
#[path = "file_history_tests/stalls.rs"]
mod stalls;

#[path = "file_history_tests/transcript.rs"]
mod transcript;

#[cfg(any(windows, target_os = "macos"))]
#[path = "file_history_tests/permissions.rs"]
mod permissions;
