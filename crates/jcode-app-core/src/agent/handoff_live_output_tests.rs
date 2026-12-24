// Purpose: Age detached shell output and run cleanup while a handed-off command or batch owns it.
// Invariants: Retain every active output source until its owning task finishes.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/handoff_live_output_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff_contract_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

fn handoff_context(project: &std::path::Path, call: &str) -> ToolContext {
    ToolContext {
        session_id: format!("{call}-{}", unique(project)),
        message_id: "message".into(),
        tool_call_id: call.into(),
        working_dir: Some(project.to_owned()),
        stdin_request_tx: None,
        graceful_shutdown_signal: Some(InterruptSignal::new()),
        execution_mode: ToolExecutionMode::AgentTurn,
    }
}

fn unique(project: &std::path::Path) -> String {
    project.file_name().unwrap().to_string_lossy().into_owned()
}

fn task_id(output: &str) -> String {
    output
        .split("task_id: ")
        .nth(1)
        .unwrap()
        .split(')')
        .next()
        .unwrap()
        .to_string()
}

/// Backdate this test's shell output files, found by their unique text, past
/// `cleanup(2)`'s cutoff. The shared task directory also holds other tests'
/// (and, outside an isolated TMPDIR, the user's) fresh files, which a
/// `cleanup(0)` would delete.
fn age_outputs_containing(id: &str, labels: &[String]) -> usize {
    let directory = crate::background::global().output_path_for(id);
    let old = std::time::SystemTime::now() - Duration::from_secs(3 * 3600);
    let mut aged = 0;
    for entry in std::fs::read_dir(directory.parent().unwrap())
        .unwrap()
        .flatten()
    {
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "output")
            && std::fs::read_to_string(&path)
                .is_ok_and(|text| labels.iter().any(|label| text.contains(label.as_str())))
        {
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(old).unwrap();
            aged += 1;
        }
    }
    aged
}

#[tokio::test]
async fn handed_off_detached_shell_keeps_its_output_file_live() {
    let _env = crate::storage::lock_test_env();
    let project = tempfile::tempdir().unwrap();
    let release = project.path().join("release");
    let first = format!("first-output-{}", unique(project.path()));
    let registry = Registry::new(Arc::new(NoRequestProvider)).await;
    let output = execute_with_background_budget(
        registry,
        "bash".into(),
        serde_json::json!({"command":format!("printf '%s\\n' '{first}'; while [ -d '{}' ] && [ ! -f '{}' ]; do sleep 0.02; done; printf 'last-output\\n'", project.path().display(),release.display()),"timeout":80}),
        handoff_context(project.path(), "live-output"),
        Default::default(),
        Duration::from_millis(20),
    ).await.unwrap();
    let id = task_id(&output.output);
    let path = crate::background::global().output_path_for(&id);
    let live = tokio::time::timeout(Duration::from_secs(3), async {
        while !tokio::fs::read_to_string(&path)
            .await
            .unwrap()
            .contains(&first)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    // The task output and the shell's own file are two names for one inode.
    let aged = if live.is_ok() {
        age_outputs_containing(&id, std::slice::from_ref(&first))
    } else {
        0
    };
    let cleanup = crate::background::global().cleanup(2).await;
    // Release before asserting, so a failing run never strands a shell.
    tokio::fs::write(&release, "go").await.unwrap();
    let finished = crate::background::global()
        .wait(&id, Duration::from_secs(10), false)
        .await
        .unwrap();
    assert!(
        live.is_ok(),
        "adopted output stays empty while the shell is still running"
    );
    assert_eq!(aged, 2, "the task must show the shell's own output file");
    assert!(cleanup.is_ok());
    assert_eq!(
        finished.task.status,
        crate::bus::BackgroundTaskStatus::Completed
    );
    let final_output = tokio::fs::read_to_string(&path).await.unwrap();
    assert!(
        final_output.contains(&first),
        "cleanup removed running output"
    );
    assert!(final_output.contains("last-output"));
}

#[tokio::test]
async fn cleanup_preserves_every_shell_source_of_a_handed_off_batch() {
    let _env = crate::storage::lock_test_env();
    let project = tempfile::tempdir().unwrap();
    let release = project.path().join("release-batch");
    let labels: Vec<_> = (0..2)
        .map(|index| format!("source-{index}-{}", unique(project.path())))
        .collect();
    let registry = Registry::new(Arc::new(NoRequestProvider)).await;
    let calls: Vec<_> = labels.iter().enumerate().map(|(index, label)| {
        let marker = project.path().join(format!("started-{index}"));
        serde_json::json!({"tool":"bash","parameters":{"command":format!(
            "printf '%s\\n' '{label}'; : > '{}'; while [ -d '{}' ] && [ ! -f '{}' ]; do sleep 0.02; done; printf '%s\\n' 'tail-{index}'",
            marker.display(), project.path().display(), release.display()),"timeout":80}})
    }).collect();
    // Adopt the batch directly: `requires_receipt` keeps the executor from
    // handing one off, and this test is about the task that owns the sources.
    let ctx = handoff_context(project.path(), "live-batch");
    let session = ctx.session_id.clone();
    let handoff = Arc::new(crate::background::ToolHandoff::default());
    let work = tokio::spawn(handoff.scope(async move {
        registry
            .execute("batch", serde_json::json!({"tool_calls":calls}), ctx)
            .await
    }));
    let id = crate::background::global()
        .adopt_handoff(Some(handoff), "batch", None, &session, true, true, work)
        .await
        .task_id;
    let ready = tokio::time::timeout(Duration::from_secs(5), async {
        while !(0..2).all(|index| project.path().join(format!("started-{index}")).exists()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .is_ok();
    // A shell runs as soon as it spawns; its tool records the source just after.
    tokio::time::sleep(Duration::from_millis(200)).await;
    // Both shell files, plus the task output linked to the first.
    let aged = if ready {
        age_outputs_containing(&id, &labels)
    } else {
        0
    };
    let cleanup = crate::background::global().cleanup(2).await;
    tokio::fs::write(&release, "go").await.unwrap();
    let finished = crate::background::global()
        .wait(&id, Duration::from_secs(10), false)
        .await
        .unwrap();
    assert!(ready, "both shells must start before cleanup");
    assert_eq!(aged, 3, "both shell files must be eligible for cleanup");
    assert!(cleanup.is_ok());
    assert_eq!(
        finished.task.status,
        crate::bus::BackgroundTaskStatus::Completed
    );
    let output = crate::background::global().output(&id).await.unwrap();
    for label in labels
        .iter()
        .map(String::as_str)
        .chain(["tail-0", "tail-1"])
    {
        assert!(output.contains(label), "cleanup lost {label}: {output}");
    }
}
