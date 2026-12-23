// Purpose: Check notification formatting and parsing with named tasks, progress sources and stalled output.
// Invariants: Keep legacy progress readable, strip terminal escapes and distinguish elapsed reviews from stalled tasks.
// Outbound module/file tree:
// crates/jcode-base/src/message/tests/notifications.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/notifications.rs
// ├── crates/jcode-base/src/message/parsing.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// └── external: std [test]
use super::*;

#[test]
fn format_background_task_notification_markdown_uses_code_block_preview() {
    let rendered = format_background_task_notification_markdown(&BackgroundTaskCompleted {
        task_id: "abc123".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: "session".to_string(),
        status: BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "[stderr] first line\n[stdout] second line\n".to_string(),
        output_file: std::path::PathBuf::from("/tmp/output.log"),
        duration_secs: 7.1,
        notify: true,
        wake: false,
    });

    assert!(
        rendered.contains("**Background task** `abc123` · `bash` · ✓ completed · 7.1s · exit 0")
    );
    assert!(rendered.contains("```text\n[stderr] first line\n[stdout] second line\n```"));
    assert!(rendered.contains("_Full output:_ `bg action=\"output\" task_id=\"abc123\"`"));
}

#[test]
fn strip_ansi_escape_sequences_removes_terminal_controls() {
    let input = concat!(
        "\u{1b}[32mgreen\u{1b}[39m ",
        "\u{1b}]8;;https://example.com\u{1b}\\link\u{1b}]8;;\u{7} ",
        "\u{1b}Pignored\u{1b}\\done",
    );

    assert_eq!(strip_ansi_escape_sequences(input), "green link done");
}

#[test]
fn format_input_shell_result_markdown_strips_ansi_from_output() {
    let rendered = format_input_shell_result_markdown(&InputShellResult {
        command: "cargo test".to_string(),
        cwd: None,
        output: "\u{1b}[32m✓\u{1b}[39m passes\n\u{1b}[2m12ms\u{1b}[22m\n".to_string(),
        exit_code: Some(0),
        duration_ms: 12,
        truncated: false,
        failed_to_start: false,
    });

    assert!(rendered.contains("  ✓ passes\n  12ms"));
    assert!(!rendered.contains('\u{1b}'));
    assert!(!rendered.contains("[32m"));
}

#[test]
fn format_background_task_notification_markdown_strips_ansi_from_preview() {
    let rendered = format_background_task_notification_markdown(&BackgroundTaskCompleted {
        task_id: "ansi123".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: "session".to_string(),
        status: BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "\u{1b}[32m✓\u{1b}[39m passes\n\u{1b}[2m12ms\u{1b}[22m\n".to_string(),
        output_file: std::path::PathBuf::from("/tmp/output.log"),
        duration_secs: 0.1,
        notify: true,
        wake: false,
    });

    assert!(rendered.contains("```text\n✓ passes\n12ms\n```"));
    assert!(!rendered.contains('\u{1b}'));
    assert!(!rendered.contains("[32m"));
}

#[test]
fn format_background_task_notification_markdown_handles_empty_preview() {
    let rendered = format_background_task_notification_markdown(&BackgroundTaskCompleted {
        task_id: "abc123".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: "session".to_string(),
        status: BackgroundTaskStatus::Failed,
        exit_code: Some(9),
        output_preview: "\n\n".to_string(),
        output_file: std::path::PathBuf::from("/tmp/output.log"),
        duration_secs: 1.0,
        notify: true,
        wake: false,
    });

    assert!(rendered.contains("✗ failed"));
    assert!(rendered.contains("_No output captured._"));
}

#[test]
fn format_background_task_notification_markdown_highlights_failure_reason() -> Result<()> {
    let rendered = format_background_task_notification_markdown(&BackgroundTaskCompleted {
        task_id: "build123".to_string(),
        tool_name: "selfdev-build".to_string(),
        display_name: Some("Build jcode".to_string()),
        session_id: "session".to_string(),
        status: BackgroundTaskStatus::Failed,
        exit_code: Some(101),
        output_preview: "[stderr]    Compiling jcode\nsccache: Compile terminated by signal 15\n[stderr] error: could not compile `jcode` (lib)".to_string(),
        output_file: std::path::PathBuf::from("/tmp/output.log"),
        duration_secs: 62.5,
        notify: true,
        wake: false,
    });

    assert!(rendered.contains("_Failure:_ sccache: Compile terminated by signal 15"));
    let parsed = parse_background_task_notification_markdown(&rendered)
        .ok_or_else(|| anyhow!("failure notification should parse"))?;
    assert_eq!(
        parsed.failure_summary.as_deref(),
        Some("sccache: Compile terminated by signal 15")
    );
    Ok(())
}

#[test]
fn format_background_task_notification_markdown_renders_superseded_status() {
    let rendered = format_background_task_notification_markdown(&BackgroundTaskCompleted {
        task_id: "abc123".to_string(),
        tool_name: "selfdev-build".to_string(),
        display_name: None,
        session_id: "session".to_string(),
        status: BackgroundTaskStatus::Superseded,
        exit_code: Some(0),
        output_preview: "Build completed, but source changed before activation".to_string(),
        output_file: std::path::PathBuf::from("/tmp/output.log"),
        duration_secs: 5.0,
        notify: true,
        wake: false,
    });

    assert!(rendered.contains("↻ superseded"));
    assert!(rendered.contains("exit 0"));
    assert!(rendered.contains("source changed before activation"));
}

#[test]
fn format_background_task_progress_markdown_uses_compact_multiline_layout() {
    let rendered = format_background_task_progress_markdown(&BackgroundTaskProgressEvent {
        task_id: "bgprogress".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: "session".to_string(),
        progress: crate::bus::BackgroundTaskProgress {
            kind: crate::bus::BackgroundTaskProgressKind::Determinate,
            percent: Some(42.0),
            message: Some("Running tests".to_string()),
            current: Some(21),
            total: Some(50),
            unit: Some("tests".to_string()),
            eta_seconds: None,
            updated_at: Utc::now().to_rfc3339(),
            source: crate::bus::BackgroundTaskProgressSource::Reported,
        },
    });

    assert!(rendered.starts_with("**Background task progress** `bgprogress` · `bash`\n\n"));
    assert!(rendered.contains("42% · Running tests"));
    assert!(rendered.contains("(reported)"));
}

#[test]
fn background_task_notifications_include_display_name_when_available() -> Result<()> {
    let rendered = format_background_task_notification_markdown(&BackgroundTaskCompleted {
        task_id: "abc123".to_string(),
        tool_name: "bash".to_string(),
        display_name: Some("Run integration tests".to_string()),
        session_id: "session".to_string(),
        status: BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done".to_string(),
        output_file: std::path::PathBuf::from("/tmp/output.log"),
        duration_secs: 7.1,
        notify: true,
        wake: false,
    });

    assert!(
        rendered.contains(
            "**Background task** `abc123` · `Run integration tests` (`bash`) · ✓ completed"
        )
    );
    let parsed = parse_background_task_notification_markdown(&rendered)
        .ok_or_else(|| anyhow!("named background task notification should parse"))?;
    assert_eq!(parsed.tool_name, "bash");
    assert_eq!(
        parsed.display_name.as_deref(),
        Some("Run integration tests")
    );
    Ok(())
}

#[test]
fn background_task_progress_notifications_include_display_name_when_available() -> Result<()> {
    let rendered = format_background_task_progress_markdown(&BackgroundTaskProgressEvent {
        task_id: "bgprogress".to_string(),
        tool_name: "bash".to_string(),
        display_name: Some("Run integration tests".to_string()),
        session_id: "session".to_string(),
        progress: crate::bus::BackgroundTaskProgress {
            kind: crate::bus::BackgroundTaskProgressKind::Determinate,
            percent: Some(42.0),
            message: Some("Running tests".to_string()),
            current: Some(21),
            total: Some(50),
            unit: Some("tests".to_string()),
            eta_seconds: None,
            updated_at: Utc::now().to_rfc3339(),
            source: crate::bus::BackgroundTaskProgressSource::Reported,
        },
    });

    assert!(rendered.starts_with(
        "**Background task progress** `bgprogress` · `Run integration tests` (`bash`)\n\n"
    ));
    let parsed = parse_background_task_progress_notification_markdown(&rendered)
        .ok_or_else(|| anyhow!("named progress notification should parse"))?;
    assert_eq!(parsed.tool_name, "bash");
    assert_eq!(
        parsed.display_name.as_deref(),
        Some("Run integration tests")
    );
    assert_eq!(parsed.summary, "42% · Running tests");
    Ok(())
}

#[test]
fn parse_background_task_progress_notification_extracts_card_fields() -> Result<()> {
    let parsed = parse_background_task_progress_notification_markdown(
        "**Background task progress** `bgprogress` · `bash`\n\n[#####-------] 42% · Running tests (reported)",
    )
    .ok_or_else(|| anyhow!("progress notification should parse"))?;

    assert_eq!(parsed.task_id, "bgprogress");
    assert_eq!(parsed.tool_name, "bash");
    assert_eq!(parsed.display_name, None);
    assert_eq!(parsed.summary, "42% · Running tests");
    assert_eq!(parsed.source.as_deref(), Some("reported"));
    assert_eq!(parsed.percent, Some(42.0));
    Ok(())
}

#[test]
fn parse_background_task_progress_notification_supports_legacy_inline_layout() -> Result<()> {
    let parsed = parse_background_task_progress_notification_markdown(
        "**Background task progress** `bgprogress` · `bash` · Release run in_progress: - 7/8 jobs completed (reported)",
    )
    .ok_or_else(|| anyhow!("legacy progress notification should parse"))?;

    assert_eq!(parsed.task_id, "bgprogress");
    assert_eq!(parsed.tool_name, "bash");
    assert_eq!(parsed.display_name, None);
    assert_eq!(
        parsed.summary,
        "Release run in_progress: - 7/8 jobs completed"
    );
    assert_eq!(parsed.source.as_deref(), Some("reported"));
    assert_eq!(parsed.percent, None);
    Ok(())
}

#[test]
fn parse_background_task_notification_keeps_paragraphs_inside_the_fence() {
    let preview = "building\n\n_Failure:_ example from a test\n\n_Full output:_ `not a command`\n\n[stderr] error: bad input";
    let body = format!(
        "**Background task** `id` · `bash` · ✗ failed · 1.0s · exit 1\n\n_Failure:_ bad input\n\n```text\n{preview}\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"id\"`"
    );
    for body in [body.clone(), body.replace('\n', "\r\n")] {
        let parsed = parse_background_task_notification_markdown(&body).unwrap();
        assert_eq!(parsed.failure_summary.as_deref(), Some("bad input"));
        assert_eq!(parsed.preview.as_deref(), Some(preview));
        assert_eq!(
            parsed.full_output_command,
            "bg action=\"output\" task_id=\"id\""
        );
    }
}

/// A command without a description is its own label, line breaks included.
#[test]
fn a_multi_line_label_still_parses_as_a_started_task() {
    let started = "**Background task started** `bg1` · `shell: cat <<E\nhi\nE`";
    let parsed = crate::message::parse_background_task_started_notification_markdown(started)
        .expect("the start is reported");
    assert_eq!(parsed.task_id, "bg1");
    assert_eq!(parsed.label, "shell: cat <<E");
}

#[test]
fn parse_background_task_notification_markdown_extracts_fields() -> Result<()> {
    let rendered = format_background_task_notification_markdown(&BackgroundTaskCompleted {
        task_id: "abc123".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: "session".to_string(),
        status: BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "[stderr] first line\n[stdout] second line\n".to_string(),
        output_file: std::path::PathBuf::from("/tmp/output.log"),
        duration_secs: 7.1,
        notify: true,
        wake: false,
    });

    let parsed = parse_background_task_notification_markdown(&rendered)
        .ok_or_else(|| anyhow!("background task notification should parse"))?;
    assert_eq!(parsed.task_id, "abc123");
    assert_eq!(parsed.tool_name, "bash");
    assert_eq!(parsed.display_name, None);
    assert_eq!(parsed.status, "✓ completed");
    assert_eq!(parsed.duration, "7.1s");
    assert_eq!(parsed.exit_label, "exit 0");
    assert_eq!(parsed.failure_summary, None);
    assert_eq!(
        parsed.preview.as_deref(),
        Some("[stderr] first line\n[stdout] second line")
    );
    assert_eq!(
        parsed.full_output_command,
        "bg action=\"output\" task_id=\"abc123\""
    );
    Ok(())
}

#[test]
fn format_background_task_stalled_markdown_renders_tail_and_guidance() {
    let rendered =
        format_background_task_stalled_markdown(&jcode_background_types::BackgroundTaskStalled {
            elapsed_review: false,
            task_id: "stall01".to_string(),
            tool_name: "bash".to_string(),
            display_name: Some("long training run".to_string()),
            session_id: "session".to_string(),
            stall_wake_seconds: 300,
            running_secs: 1234.5,
            output_tail: "epoch 3/10\nloss 0.42\n".to_string(),
            output_file: std::path::PathBuf::from("/tmp/output.log"),
            notify: true,
            wake: true,
        });

    assert!(rendered.contains(
        "**Background task stalled** `stall01` · `long training run` (`bash`) · no output or progress for 300s (running 1234s total)"
    ));
    assert!(rendered.contains("```text\nepoch 3/10\nloss 0.42\n```"));
    assert!(rendered.contains("bg action=\"status\" task_id=\"stall01\""));
    assert!(rendered.contains("bg action=\"cancel\" task_id=\"stall01\""));
    assert!(rendered.contains("re-arms if output resumes"));
}

#[test]
fn format_background_task_stalled_markdown_handles_empty_tail() {
    let rendered =
        format_background_task_stalled_markdown(&jcode_background_types::BackgroundTaskStalled {
            elapsed_review: false,
            task_id: "stall02".to_string(),
            tool_name: "bash".to_string(),
            display_name: None,
            session_id: "session".to_string(),
            stall_wake_seconds: 60,
            running_secs: 61.0,
            output_tail: String::new(),
            output_file: std::path::PathBuf::from("/tmp/output.log"),
            notify: true,
            wake: true,
        });

    assert!(rendered.contains(
        "**Background task stalled** `stall02` · `bash` · no output or progress for 60s"
    ));
    assert!(rendered.contains("_No output captured yet._"));
}

#[test]
fn elapsed_review_reports_runtime_without_claiming_silence() {
    let message =
        format_background_task_stalled_markdown(&jcode_background_types::BackgroundTaskStalled {
            elapsed_review: true,
            task_id: "active".into(),
            tool_name: "bash".into(),
            display_name: None,
            session_id: "session".into(),
            stall_wake_seconds: 60,
            running_secs: 65.0,
            output_tail: "step 3".into(),
            output_file: Default::default(),
            notify: true,
            wake: true,
        });
    for expected in [
        "elapsed review",
        "running 65s",
        "step 3",
        "slow step",
        "without restarting",
    ] {
        assert!(message.contains(expected), "{message}");
    }
    assert!(!message.contains("stalled") && !message.contains("no output or progress"));
}
