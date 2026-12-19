// Purpose: Exercise foreground completion, promotion, cancellation and excerpt limits using linked searches.
// Invariants: Wait for the worker stop signal on cancellation and check that promotion preserves the eventual result.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/agentgrep_tests.rs
// ├── crates/jcode-app-core/src/tool/agentgrep.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/args.rs
// ├── crates/jcode-app-core/src/tool/agentgrep/context.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_args_tests.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_helpers_01_tests.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_search_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── external: agentgrep [test]
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/agentgrep_tests.rs
// ├── crates/jcode-app-core/src/tool/agentgrep.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_args_tests.rs
// └── crates/jcode-app-core/src/tool/agentgrep_search_tests.rs
use super::*;
use chrono::Duration;
use std::fs;

fn test_ctx(root: &Path) -> ToolContext {
    ToolContext {
        session_id: "test".to_string(),
        message_id: "test".to_string(),
        tool_call_id: "test".to_string(),
        working_dir: Some(root.to_path_buf()),
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: super::super::ToolExecutionMode::Direct,
    }
}

fn test_exposure(message_index: usize, total_messages: usize) -> ExposureDescriptor {
    ExposureDescriptor {
        timestamp: Some(Utc::now()),
        message_index,
        total_messages,
        compaction_cutoff: None,
    }
}

fn grep_input(query: &str, max_regions: Option<usize>) -> AgentGrepInput {
    AgentGrepInput {
        mode: "grep".to_string(),
        query: Some(query.to_string()),
        file: None,
        terms: None,
        regex: Some(false),
        path: None,
        glob: None,
        file_type: None,
        hidden: None,
        no_ignore: None,
        max_files: None,
        max_regions,
        full_region: None,
        debug_plan: None,
        debug_score: None,
        paths_only: None,
    }
}

#[tokio::test]
async fn foreground_budget_returns_fast_search_result_directly() {
    let handle = spawn_cancellable_search(|| Ok(ToolOutput::new("fast result")));
    let output = await_or_background_search(
        handle,
        std::time::Duration::from_secs(1),
        "fast search".to_string(),
        "agentgrep-fast-test".to_string(),
    )
    .await
    .expect("fast search should complete in foreground");

    assert_eq!(output.output, "fast result");
    assert!(output.metadata.is_none());
}

#[tokio::test]
async fn foreground_budget_promotes_slow_search_without_cancelling_it() {
    let handle = tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        Ok(ToolOutput::new("eventual search result"))
    });
    let output = await_or_background_search(
        handle,
        std::time::Duration::from_millis(1),
        "slow search".to_string(),
        "agentgrep-slow-test".to_string(),
    )
    .await
    .expect("slow search should be promoted");
    let metadata = output.metadata.expect("expected background metadata");

    assert_eq!(metadata["background"], true);
    assert_eq!(metadata["timeout_promoted"], true);
    assert_eq!(metadata["foreground_timeout_ms"], 1);
    assert!(output.output.contains("continuing in background"));
    assert!(
        output
            .output
            .contains(crate::tool::BACKGROUND_WAIT_GUIDANCE)
    );
    assert!(!output.output.contains("Use `bg"));

    // The adopted handle must remain alive after the foreground call returns.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let output_path = metadata["output_file"].as_str().expect("output path");
    let saved = tokio::fs::read_to_string(output_path)
        .await
        .expect("background manager should persist the eventual result");
    assert!(saved.contains("eventual search result"));
}

// Repeat real linked searches until the shared scope rejects work. Unlike a
// token mock, this proves the dependency observes the worker's installed scope.
fn repeating_search(
    root: PathBuf,
) -> (
    tokio::task::JoinHandle<Result<ToolOutput>>,
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Receiver<String>,
) {
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (stopped_tx, stopped_rx) = tokio::sync::oneshot::channel();
    let handle = spawn_cancellable_search(move || {
        let mut started = Some(started_tx);
        loop {
            match execute_linked_agentgrep(&grep_input("needle", None), &test_ctx(&root), None) {
                Ok(_) => {
                    if let Some(tx) = started.take() {
                        let _ = tx.send(());
                    }
                }
                Err(error) => {
                    let _ = stopped_tx.send(error.to_string());
                    return Err(error);
                }
            }
        }
    });
    (handle, started_rx, stopped_rx)
}

async fn assert_search_stopped(stopped: tokio::sync::oneshot::Receiver<String>) {
    let error = tokio::time::timeout(std::time::Duration::from_secs(5), stopped)
        .await
        .expect("blocking linked search must terminate promptly")
        .expect("blocking worker must report its cancellation");
    assert!(error.contains("cancel"), "unexpected failure: {error}");
}

#[tokio::test]
async fn search_cancellation_foreground_future_stops_linked_search() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("input.rs"), "fn needle() {}\n").unwrap();
    let (handle, started, stopped) = repeating_search(root.path().to_path_buf());
    let foreground = tokio::spawn(await_or_background_search(
        handle,
        std::time::Duration::from_secs(60),
        "cancel foreground".into(),
        "agentgrep-cancel-foreground".into(),
    ));
    tokio::time::timeout(std::time::Duration::from_secs(5), started)
        .await
        .unwrap()
        .unwrap();
    foreground.abort();
    let _ = foreground.await;
    assert_search_stopped(stopped).await;
}

#[tokio::test]
async fn search_cancellation_dropping_owner_stops_linked_search() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("input.rs"), "fn needle() {}\n").unwrap();
    let (handle, started, stopped) = repeating_search(root.path().to_path_buf());
    let owner = SearchTaskOwner(Some(handle));
    tokio::time::timeout(std::time::Duration::from_secs(5), started)
        .await
        .unwrap()
        .unwrap();
    drop(owner);
    assert_search_stopped(stopped).await;
}

#[tokio::test]
async fn search_cancellation_promoted_search_lives_until_background_cancel() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("input.rs"), "fn needle() {}\n").unwrap();
    let (handle, started, mut stopped) = repeating_search(root.path().to_path_buf());
    tokio::time::timeout(std::time::Duration::from_secs(5), started)
        .await
        .unwrap()
        .unwrap();
    let output = await_or_background_search(
        handle,
        std::time::Duration::from_millis(1),
        "promoted cancellation".into(),
        "agentgrep-promoted-cancel".into(),
    )
    .await
    .unwrap();
    // Let the async owner and blocking worker run after handoff. An accidental
    // abort during promotion must be observed before we request cancellation.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(matches!(
        stopped.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    let metadata = output.metadata.unwrap();
    let task_id = metadata["task_id"].as_str().unwrap();
    assert!(crate::background::global().cancel(task_id).await.unwrap());
    assert_search_stopped(stopped).await;
}

#[tokio::test]
async fn search_cancellation_background_reload_stops_linked_search() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("input.rs"), "fn needle() {}\n").unwrap();
    let (handle, started, stopped) = repeating_search(root.path().to_path_buf());
    tokio::time::timeout(std::time::Duration::from_secs(5), started)
        .await
        .unwrap()
        .unwrap();
    let output_dir = tempfile::tempdir().unwrap();
    let manager =
        crate::background::BackgroundTaskManager::with_output_dir(output_dir.path().to_path_buf());
    manager.adopt("agentgrep", "reload-search", handle).await;
    assert_eq!(
        manager
            .abort_live_tasks_for_reload_with_grace(std::time::Duration::ZERO)
            .await,
        1
    );
    assert_search_stopped(stopped).await;
}

#[test]
fn agentgrep_rejects_missing_session_cwd_instead_of_using_process_cwd() {
    let mut ctx = test_ctx(Path::new("/unused"));
    ctx.working_dir = None;

    let error = run_agentgrep_blocking(&grep_input("needle", None), &ctx)
        .expect_err("workspace search without a session cwd must fail");

    assert!(error.to_string().contains("session working directory"));
}

#[test]
fn render_compacts_huge_grep_match_lines() {
    let args = GrepArgs {
        query: "set_status_notice".to_string(),
        regex: false,
        file_type: None,
        json: false,
        paths_only: false,
        hidden: false,
        no_ignore: false,
        no_follow: false,
        path: None,
        glob: None,
    };
    let line = format!(
        "{{\"output\":\"{}set_status_notice{}\"}}",
        "a".repeat(800),
        "b".repeat(800)
    );

    let compact = ::agentgrep::render::compact_rendered_match_line(&line, &args);

    assert!(compact.contains("set_status_notice"));
    assert!(compact.contains("[truncated:"), "{compact}");
    assert!(
        compact.chars().count() < 340,
        "compact output should be bounded, got {} chars: {compact}",
        compact.chars().count()
    );
}

#[test]
fn render_compacts_huge_trace_region_body_lines() {
    let line = format!("function handleAuth(){{{}}}", "var x=1;".repeat(2000));

    let compact = ::agentgrep::render::compact_region_body_line(&line);

    assert!(compact.contains("[truncated:"), "{compact}");
    assert!(
        compact.chars().count() < 340,
        "compact region body line should be bounded, got {} chars",
        compact.chars().count()
    );

    let short = "fn small() {}";
    assert_eq!(::agentgrep::render::compact_region_body_line(short), short);
}

#[test]
fn grep_max_regions_limits_rendered_match_excerpts() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::write(
        temp.path().join("a.rs"),
        "fn one() { status_notice(); }\nfn two() { status_notice(); }\nfn three() { status_notice(); }\n",
    )
    .expect("write file");

    let output = execute_linked_agentgrep(
        &grep_input("status_notice", Some(2)),
        &test_ctx(temp.path()),
        None,
    )
    .expect("agentgrep execute")
    .output;

    assert_eq!(output.matches("      - @ ").count(), 2, "{output}");
    assert!(
        output.contains("1 more matches omitted (max_regions=2)"),
        "{output}"
    );
}

#[test]
fn grep_caps_non_code_file_match_excerpts_by_default() {
    let temp = tempfile::tempdir().expect("tempdir");
    fs::write(
        temp.path().join("timeline.json"),
        (0..5)
            .map(|idx| format!("{{\"event\":\"status_notice {idx}\"}}\n"))
            .collect::<String>(),
    )
    .expect("write file");

    let output = execute_linked_agentgrep(
        &grep_input("status_notice", None),
        &test_ctx(temp.path()),
        None,
    )
    .expect("agentgrep execute")
    .output;

    assert_eq!(output.matches("      - @ ").count(), 3, "{output}");
    assert!(
        output.contains("2 more non-code matches omitted"),
        "{output}"
    );
}

#[path = "agentgrep_args_tests.rs"]
mod args_tests;

#[path = "agentgrep_search_tests.rs"]
mod search_tests;

include!("agentgrep_helpers_01_tests.rs");
