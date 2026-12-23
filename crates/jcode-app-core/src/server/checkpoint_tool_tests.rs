// Purpose: Replay edit, write, move and partial patch operations against a rewind checkpoint.
// Invariants: Check exact original bytes and removal of files created after the checkpoint.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/checkpoint_tool_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn checkpoint_tools_restore_edits_writes_moves_and_partial_patches() {
    use crate::message::Role;
    use crate::tool::{ToolContext, ToolExecutionMode};
    let _env_lock = crate::storage::lock_test_env();
    let _environment = IsolatedReloadRecoveryEnv::new();
    let work = tempfile::tempdir().unwrap();
    let directory = std::fs::canonicalize(work.path()).unwrap();
    let initial = [
        ("source.txt", b"original draft\n".as_slice()),
        ("destination.txt", b"existing destination\n".as_slice()),
        ("delete.txt", b"retain this\n".as_slice()),
        ("binary.dat", &[0, 255, 3, 128]),
    ];
    for (name, bytes) in initial {
        std::fs::write(directory.join(name), bytes).unwrap();
    }
    let mut session = Session::create(None, None);
    session.working_dir = Some(directory.to_string_lossy().into_owned());
    let checkpoint = session
        .create_rewind_checkpoint("change the files")
        .unwrap();
    let message_id = session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "change the files".into(),
            cache_control: None,
        }],
    );
    session
        .bind_rewind_checkpoint(&checkpoint.id, &message_id)
        .unwrap();
    session.save().unwrap();
    let provider: Arc<dyn Provider> = Arc::new(RewindEditingProvider::default());
    let registry = Registry::new(provider).await;
    let context = ToolContext {
        session_id: session.id.clone(),
        message_id,
        tool_call_id: "rewind-coverage".into(),
        working_dir: Some(directory.clone()),
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::Direct,
    };
    for (tool, input) in [
        (
            "edit",
            json!({"file_path":"source.txt","old_string":"original","new_string":"edited"}),
        ),
        (
            "edit",
            json!({"file_path":"source.txt","old_string":"edited","new_string":"replaced"}),
        ),
        (
            "write",
            json!({"file_path":"binary.dat","content":"text now\n"}),
        ),
        (
            "apply_patch",
            json!({"patch_text":"*** Begin Patch\n*** Update File: source.txt\n*** Move to: destination.txt\n@@\n-replaced draft\n+moved draft\n*** Delete File: delete.txt\n*** Add File: created.txt\n+created\n*** End Patch"}),
        ),
        (
            "apply_patch",
            json!({"patch_text":"--- a/destination.txt\n+++ b/destination.txt\n@@ -1 +1 @@\n-moved draft\n+unified patch\n"}),
        ),
    ] {
        registry
            .execute(tool, input, context.clone())
            .await
            .unwrap();
    }
    // A later failure must not hide an earlier mutation in the same patch.
    let _partial = registry.execute("apply_patch", json!({
        "patch_text":"*** Begin Patch\n*** Add File: partial.txt\n+first hunk succeeded\n*** Update File: missing.txt\n@@\n-absent\n+cannot match\n*** End Patch"
    }), context).await;
    assert!(directory.join("partial.txt").exists());
    assert!(!directory.join("source.txt").exists());
    assert!(!directory.join("delete.txt").exists());
    assert_eq!(
        std::fs::read(directory.join("destination.txt")).unwrap(),
        b"unified patch\n"
    );
    let restored = session
        .rewind_checkpoint(&checkpoint.id, RewindMode::FilesOnly)
        .await
        .unwrap();
    assert_eq!(restored.restored_files, 6);
    for (name, bytes) in initial {
        assert_eq!(
            std::fs::read(directory.join(name)).unwrap(),
            bytes,
            "{name}"
        );
    }
    assert!(!directory.join("created.txt").exists());
    assert!(!directory.join("partial.txt").exists());
    assert_eq!(session.messages.len(), 1);
}
