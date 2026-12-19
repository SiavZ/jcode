// Purpose: Check transcript-only target availability when file history cannot be read.
// Invariants: Do not downgrade interrupted restore failures to missing optional history.
// Outbound module/file tree:
// crates/jcode-base/src/file_history_listing_tests.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::tests::{fixture, user};
use super::*;
use crate::message::{ContentBlock, Role};
use jcode_session_types::RewindMode;

#[test]
fn unavailable_history_keeps_transcript_only_targets_and_durable_rewind() {
    let _env = crate::storage::lock_test_env();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            for unreadable in [false, true] {
                let (_home, work) = fixture();
                let path = work.path().join("file");
                fs::write(&path, b"before").unwrap();
                let mut session = crate::session::Session::create(None, None);
                user(&mut session, "first");
                let text = |value: &str| ContentBlock::Text {
                    text: value.into(),
                    cache_control: None,
                };
                session.add_message(Role::Assistant, vec![text("first reply")]);
                mutate(&session.id, &path, Some(b"after")).unwrap();
                let sidecar = directory(&session.id).unwrap().join("history.json");
                if unreadable {
                    fs::remove_file(&sidecar).unwrap();
                    fs::create_dir(&sidecar).unwrap();
                } else {
                    fs::write(&sidecar, b"{damaged history").unwrap();
                }
                assert!(session.create_rewind_checkpoint("second").is_err());
                let input_id = session.add_message(
                    Role::User,
                    vec![
                        text("second"),
                        ContentBlock::Image {
                            media_type: "image/png".into(),
                            data: "aHVtYW4=".into(),
                        },
                    ],
                );
                session.add_message(Role::Assistant, vec![text("second reply")]);
                session.save().unwrap();
                let before_ids: Vec<_> = session
                    .messages
                    .iter()
                    .map(|message| message.id.clone())
                    .collect();
                let targets = session.rewind_checkpoints().unwrap();
                let id = format!("message:{input_id}");
                assert!(
                    targets
                        .iter()
                        .any(|target| target.id == id && target.prompt == "second")
                );
                assert!(
                    targets
                        .iter()
                        .all(|target| !target.can_restore_files && target.changed_file_count == 0)
                );
                for mode in [RewindMode::FilesOnly, RewindMode::ConversationAndFiles] {
                    assert!(session.rewind_checkpoint(&id, mode).await.is_err());
                    assert_eq!(
                        session
                            .messages
                            .iter()
                            .map(|message| &message.id)
                            .collect::<Vec<_>>(),
                        before_ids.iter().collect::<Vec<_>>()
                    );
                    assert_eq!(fs::read(&path).unwrap(), b"after");
                }
                let restored = session
                    .rewind_checkpoint(&id, RewindMode::ConversationOnly)
                    .await
                    .unwrap();
                assert_eq!(restored.prompt, "second");
                assert_eq!(
                    restored.images,
                    vec![("image/png".into(), "aHVtYW4=".into())]
                );
                assert_eq!(restored.restored_files, 0);
                assert_eq!(session.messages.len(), 2);
                let saved = crate::session::Session::load(&session.id).unwrap();
                assert_eq!(
                    saved
                        .messages
                        .iter()
                        .map(|message| &message.id)
                        .collect::<Vec<_>>(),
                    session
                        .messages
                        .iter()
                        .map(|message| &message.id)
                        .collect::<Vec<_>>()
                );
                assert_eq!(fs::read(&path).unwrap(), b"after");
                if unreadable {
                    assert!(sidecar.is_dir());
                } else {
                    assert_eq!(fs::read(&sidecar).unwrap(), b"{damaged history");
                }
                assert!(
                    session
                        .rewind_checkpoint(&id, RewindMode::ConversationOnly)
                        .await
                        .is_err()
                );
            }
        });
}

#[test]
fn unfinished_file_restore_errors_still_block_transcript_rewind() {
    let _env = crate::storage::lock_test_env();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            for missing_backup in [false, true] {
                let (_home, work) = fixture();
                let path = fs::canonicalize(work.path()).unwrap().join("file");
                fs::write(&path, b"before").unwrap();
                let mut session = crate::session::Session::create(None, None);
                user(&mut session, "first");
                mutate(&session.id, &path, Some(b"after")).unwrap();
                let dir = directory(&session.id).unwrap();
                let mut history = load(&dir).unwrap();
                let change = Change {
                    path: path.clone(),
                    before: history.expected[&path].clone(),
                    after: history.checkpoints[0].before[&path].clone(),
                };
                history.restoring = vec![change.clone()];
                save(&dir, &history).unwrap();
                apply(&dir, &change, false).unwrap();
                if missing_backup {
                    let backup = dir.join("blobs").join(change.before.blob.as_ref().unwrap());
                    assert!(backup.is_file());
                    fs::remove_file(backup).unwrap();
                } else {
                    fs::write(&path, b"external change").unwrap();
                }
                let original_file = fs::read(&path).unwrap();
                let original_sidecar = fs::read(dir.join("history.json")).unwrap();
                let original_ids: Vec<_> = session
                    .messages
                    .iter()
                    .map(|message| message.id.clone())
                    .collect();
                assert!(session.rewind_checkpoints().is_err());
                let id = format!("message:{}", original_ids[0]);
                assert!(
                    session
                        .rewind_checkpoint(&id, RewindMode::ConversationOnly)
                        .await
                        .is_err()
                );
                let saved = crate::session::Session::load(&session.id).unwrap();
                assert_eq!(
                    session
                        .messages
                        .iter()
                        .map(|message| &message.id)
                        .collect::<Vec<_>>(),
                    original_ids.iter().collect::<Vec<_>>()
                );
                assert_eq!(
                    saved
                        .messages
                        .iter()
                        .map(|message| &message.id)
                        .collect::<Vec<_>>(),
                    original_ids.iter().collect::<Vec<_>>()
                );
                assert_eq!(fs::read(&path).unwrap(), original_file);
                assert_eq!(
                    fs::read(dir.join("history.json")).unwrap(),
                    original_sidecar
                );
            }
        });
}
