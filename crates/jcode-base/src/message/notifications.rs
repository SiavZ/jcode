// Purpose: Format shell results, progress, completion and stall notices for display.
// Invariants: Strip terminal controls from output, protect fenced previews and distinguish elapsed reviews from silence.
// Outbound module/file tree:
// crates/jcode-base/src/message/notifications.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/message/notifications.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/tests/notifications.rs
// ├── crates/jcode-harness-api-server/src/background_progress_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
use super::*;

fn sanitize_fenced_block(text: &str) -> String {
    text.replace("```", "``\u{200b}`")
}

pub use jcode_tool_types::failure::strip_ansi_escape_sequences;

pub fn format_input_shell_result_markdown(shell: &InputShellResult) -> String {
    let status = if shell.failed_to_start {
        "✗ failed to start".to_string()
    } else if shell.exit_code == Some(0) {
        "✓ exit 0".to_string()
    } else if let Some(code) = shell.exit_code {
        format!("✗ exit {}", code)
    } else {
        "✗ terminated".to_string()
    };

    let mut meta = vec![status, Message::format_duration(shell.duration_ms)];
    if let Some(cwd) = shell.cwd.as_deref() {
        meta.push(format!("cwd {}", cwd));
    }
    if shell.truncated {
        meta.push("truncated".to_string());
    }

    let mut message = format!(
        "Shell command · {}\n\n{}",
        meta.join(" · "),
        indent_block(&shell.command)
    );

    let output = strip_ansi_escape_sequences(&shell.output);
    if output.trim().is_empty() {
        message.push_str("\n\nNo output.");
    } else {
        message.push_str("\n\n");
        message.push_str(&indent_block(output.trim_end()));
    }

    message
}

fn indent_block(text: &str) -> String {
    text.lines()
        .map(|line| format!("  {}", line))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn input_shell_status_notice(shell: &InputShellResult) -> String {
    if shell.failed_to_start {
        "Shell command failed to start".to_string()
    } else if shell.exit_code == Some(0) {
        "Shell command completed".to_string()
    } else if let Some(code) = shell.exit_code {
        format!("Shell command failed (exit {})", code)
    } else {
        "Shell command terminated".to_string()
    }
}

fn format_background_task_status(status: &BackgroundTaskStatus) -> &'static str {
    match status {
        BackgroundTaskStatus::Completed => "✓ completed",
        BackgroundTaskStatus::Superseded => "↻ superseded",
        BackgroundTaskStatus::Failed => "✗ failed",
        BackgroundTaskStatus::Running => "running",
    }
}

fn normalize_background_task_preview(preview: &str) -> Option<String> {
    let normalized = strip_ansi_escape_sequences(preview)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let trimmed = normalized.trim_end();
    if trimmed.trim().is_empty() {
        None
    } else {
        Some(sanitize_fenced_block(trimmed))
    }
}

fn sanitize_background_task_label(text: &str) -> String {
    text.replace('`', "'")
}

fn background_task_display_name<'a>(
    tool_name: &'a str,
    display_name: Option<&'a str>,
) -> Option<&'a str> {
    display_name
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != tool_name)
}

fn background_task_header_label(tool_name: &str, display_name: Option<&str>) -> String {
    if let Some(display_name) = background_task_display_name(tool_name, display_name) {
        format!(
            "`{}` (`{}`)",
            sanitize_background_task_label(display_name),
            sanitize_background_task_label(tool_name)
        )
    } else {
        format!("`{}`", sanitize_background_task_label(tool_name))
    }
}

pub fn background_task_display_label(tool_name: &str, display_name: Option<&str>) -> String {
    background_task_display_name(tool_name, display_name)
        .unwrap_or(tool_name)
        .to_string()
}

fn background_task_failure_summary(preview: &str) -> Option<String> {
    let normalized = super::parsing::normalize_line_endings(preview);
    jcode_tool_types::failure::parse_known_tool_failure(&normalized)
        .filter(|failure| !failure.is_exit_only())
        .map(|failure| redact_preview_secrets(&failure.reason))
}

pub fn format_background_task_notification_markdown(task: &BackgroundTaskCompleted) -> String {
    let exit_code = task
        .exit_code
        .map(|code| format!("exit {}", code))
        .unwrap_or_else(|| "exit n/a".to_string());

    let mut message = format!(
        "**Background task** `{}` · {} · {} · {:.1}s · {}",
        task.task_id,
        background_task_header_label(&task.tool_name, task.display_name.as_deref()),
        format_background_task_status(&task.status),
        task.duration_secs,
        exit_code,
    );

    if matches!(task.status, BackgroundTaskStatus::Failed) {
        // Completion events are formatted on delivery. Preserve the inferred call
        // time so the UI can show age rather than confusing runtime with age.
        if let Ok(elapsed) = std::time::Duration::try_from_secs_f64(task.duration_secs)
            && let Ok(elapsed) = chrono::Duration::from_std(elapsed)
            && let Some(called_at) = chrono::Utc::now().checked_sub_signed(elapsed)
        {
            message.push_str(&format!("\n\n_Called at:_ `{}`", called_at.to_rfc3339()));
        }
    }

    if matches!(task.status, BackgroundTaskStatus::Failed)
        && let Some(summary) = background_task_failure_summary(&task.output_preview)
    {
        message.push_str(&format!(
            "\n\n_Failure:_ {}",
            sanitize_fenced_block(&summary)
        ));
    }

    if let Some(preview) = normalize_background_task_preview(&task.output_preview) {
        message.push_str(&format!("\n\n```text\n{}\n```", preview));
    } else {
        message.push_str("\n\n_No output captured._");
    }

    message.push_str(&format!(
        "\n\n_Full output:_ `bg action=\"output\" task_id=\"{}\"`",
        task.task_id
    ));

    message
}

pub fn format_background_task_progress_markdown(task: &BackgroundTaskProgressEvent) -> String {
    format!(
        "**Background task progress** `{}` · {}\n\n{}",
        task.task_id,
        background_task_header_label(&task.tool_name, task.display_name.as_deref()),
        jcode_background_types::format_progress_display(&task.progress, 12)
    )
}

pub fn format_background_task_stalled_markdown(
    task: &jcode_background_types::BackgroundTaskStalled,
) -> String {
    let label = background_task_header_label(&task.tool_name, task.display_name.as_deref());
    let mut message = if task.elapsed_review {
        format!(
            "**Background task elapsed review** `{}` · {} · running {:.0}s total",
            task.task_id, label, task.running_secs
        )
    } else {
        format!(
            "**Background task stalled** `{}` · {} · no output or progress for {}s (running {:.0}s total)",
            task.task_id, label, task.stall_wake_seconds, task.running_secs,
        )
    };

    if let Some(tail) = normalize_background_task_preview(&task.output_tail) {
        message.push_str(&format!("\n\nLast output:\n```text\n{}\n```", tail));
    } else {
        message.push_str("\n\n_No output captured yet._");
    }

    if task.elapsed_review {
        message.push_str(&format!("\n\nInspect recent progress with `bg action=\"status\" task_id=\"{}\"` and the output above. If the task is slower than expected, identify the slow step and look for avoidable waiting or repeated work. Leave healthy work running without restarting it.", task.task_id));
        return message;
    }
    message.push_str(&format!(
        "\n\nThe task is still running. Inspect it (`bg action=\"status\" task_id=\"{}\"`, `bg action=\"output\" task_id=\"{}\"`) and decide whether to keep waiting or cancel it (`bg action=\"cancel\" task_id=\"{}\"`). The watchdog re-arms if output resumes.",
        task.task_id, task.task_id, task.task_id
    ));

    message
}

pub fn format_model_refresh_progress_markdown(detail: &str, percent: Option<u8>) -> String {
    let detail = detail.trim();
    let progress = percent
        .map(|percent| format!("{}% · {}", percent.min(100), detail))
        .unwrap_or_else(|| detail.to_string());
    format!(
        "**Background task progress** `refresh-model-list` · `Model list refresh` (`catalog`)\n\n{}",
        progress
    )
}

pub fn background_task_status_notice(task: &BackgroundTaskCompleted) -> String {
    let label = background_task_display_label(&task.tool_name, task.display_name.as_deref());
    match task.status {
        BackgroundTaskStatus::Completed => {
            format!("Background task completed · {}", label)
        }
        BackgroundTaskStatus::Superseded => {
            format!("Background task superseded · {}", label)
        }
        BackgroundTaskStatus::Failed => match task.exit_code {
            Some(code) => format!("Background task failed · {} · exit {}", label, code),
            None => format!("Background task failed · {}", label),
        },
        BackgroundTaskStatus::Running => format!("Background task running · {}", label),
    }
}
