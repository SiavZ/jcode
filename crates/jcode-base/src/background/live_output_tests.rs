//! Purpose: Verify a handed-off call shows shell output that starts after adoption, and cleanup keeps every running source.
use super::*;

#[tokio::test]
async fn first_source_after_adoption_is_live_and_every_source_survives_cleanup() {
    let directory = tempfile::tempdir().unwrap();
    let manager = BackgroundTaskManager::with_output_dir(directory.path().to_owned());
    let handoff = Arc::new(ToolHandoff::default());
    let first = directory.path().join("first.output");
    let second = directory.path().join("second.output");
    let (attach, attached) = tokio::sync::oneshot::channel();
    let (release, wait) = tokio::sync::oneshot::channel();
    let (first_path, second_path) = (first.clone(), second.clone());
    let work = tokio::spawn(handoff.scope(async move {
        // Both shells start only after the call was handed off.
        attached.await.unwrap();
        std::fs::write(&first_path, "first").unwrap();
        std::fs::write(&second_path, "second").unwrap();
        ToolHandoff::set_current_output_file(&first_path);
        ToolHandoff::set_current_output_file(&second_path);
        ToolHandoff::set_current_output_file(&first_path);
        wait.await.unwrap();
        Ok(jcode_tool_types::ToolOutput::new("final-result"))
    }));
    let task = manager
        .adopt_handoff(
            Some(Arc::clone(&handoff)),
            "bash",
            None,
            "live-test",
            false,
            false,
            work,
        )
        .await;
    assert_eq!(manager.output(&task.task_id).await.unwrap(), "");
    attach.send(()).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while handoff.output_sources().len() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    std::fs::write(&first, "first-live").unwrap();
    assert_eq!(manager.output(&task.task_id).await.unwrap(), "first-live");

    let preview = manager
        .cleanup_filtered(0, &std::collections::HashSet::new(), true)
        .await
        .unwrap();
    assert!(preview.skipped_running_files >= 2, "{preview:?}");
    manager.cleanup(0).await.unwrap();
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "first-live");
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "second");

    release.send(()).unwrap();
    manager
        .wait(&task.task_id, std::time::Duration::from_secs(5), false)
        .await
        .unwrap();
    std::fs::write(&first, "late-write").unwrap();
    assert_eq!(manager.output(&task.task_id).await.unwrap(), "final-result");
    manager.cleanup(0).await.unwrap();
    assert!(!first.exists(), "completed task retained its live source");
    assert!(!second.exists(), "completed task retained its live source");
}
