// Purpose: Wait on one or many background tasks for completion, progress, stalls or user input and render the wait result.
// Invariants: A blocking wait registers a wait reason and holds model delivery for its task, and user input ends the wait early while the task keeps running and its completion still reaches the model.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bg/wait.rs
// ├── crates/jcode-app-core/src/tool/bg.rs
// ├── crates/jcode-app-core/src/tool/bg_delivery.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

const USER_INPUT_WAIT_NOTE: &str = "Wait ended early because the user sent a message. The task is still running in the background. Respond to the user first, then wait again if still needed.";

async fn user_input_wait_output(
    manager: &background::BackgroundTaskManager,
    task_id: &str,
) -> ToolOutput {
    let task = manager.status(task_id).await;
    let mut output = format!("{USER_INPUT_WAIT_NOTE}\n\n");
    if let Some(task) = &task {
        output.push_str(&format_task_details(task));
    }
    ToolOutput::new(output)
        .with_title(format!("bg wait {}", task_id))
        .with_metadata(json!({
            "task_id": task_id,
            "wait_reason": "user_message",
            "timed_out": false,
            "status": task.as_ref().map(|task| status_label(&task.status)),
        }))
}

fn wait_reason_label(reason: background::BackgroundTaskWaitReason) -> &'static str {
    match reason {
        background::BackgroundTaskWaitReason::AlreadyFinished => "already_finished",
        background::BackgroundTaskWaitReason::Finished => "finished",
        background::BackgroundTaskWaitReason::Progress => "progress",
        background::BackgroundTaskWaitReason::Checkpoint => "checkpoint",
        background::BackgroundTaskWaitReason::Stalled => "stalled",
        background::BackgroundTaskWaitReason::Timeout => "timeout",
    }
}

fn task_label(task: &background::TaskStatusFile) -> String {
    crate::message::background_task_display_label(&task.tool_name, task.display_name.as_deref())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Name what is being waited on so status rows say more than "a background task".
fn task_wait_reason(task: &background::TaskStatusFile) -> String {
    format!("Waiting for {}", task_label(task))
}

pub(super) async fn wait_many_polling(
    manager: &background::BackgroundTaskManager,
    session_id: &str,
    task_ids: &[String],
    max_wait: Duration,
    return_on_progress: bool,
    mode: &str,
) -> Result<(String, Vec<background::TaskStatusFile>)> {
    let deadline = Instant::now() + max_wait;
    let mut last_progress = std::collections::HashMap::new();
    let mut wait_guard = None;
    for task_id in task_ids {
        if let Some(task) = manager.status(task_id).await {
            last_progress.insert(task_id.clone(), task.progress.clone());
        }
    }

    loop {
        let mut tasks = Vec::new();
        for task_id in task_ids {
            if let Some(task) = manager.status(task_id).await {
                tasks.push(task);
            }
        }

        if mode == "first_failure"
            && tasks
                .iter()
                .any(|task| matches!(task.status, BackgroundTaskStatus::Failed))
        {
            return Ok(("first_failure".to_string(), tasks));
        }
        if mode == "all" && tasks.iter().all(|task| is_terminal(&task.status)) {
            return Ok(("all_finished".to_string(), tasks));
        }
        if mode != "all" && tasks.iter().any(|task| is_terminal(&task.status)) {
            return Ok(("any_finished".to_string(), tasks));
        }
        if return_on_progress {
            for task in &tasks {
                let previous = last_progress.get(&task.task_id).cloned().unwrap_or(None);
                if task.progress != previous {
                    return Ok(("progress".to_string(), tasks));
                }
            }
        }

        if Instant::now() >= deadline {
            return Ok(("timeout".to_string(), tasks));
        }
        for task in &tasks {
            last_progress.insert(task.task_id.clone(), task.progress.clone());
        }
        wait_guard.get_or_insert_with(|| {
            let running: Vec<_> = tasks
                .iter()
                .filter(|task| !is_terminal(&task.status))
                .collect();
            let reason = match running.as_slice() {
                [task] => task_wait_reason(task),
                _ => format!(
                    "Waiting for {} background tasks: {}",
                    running.len(),
                    running
                        .iter()
                        .map(|task| task_label(task))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            };
            crate::wait_registry::register(session_id, &reason)
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

pub(super) async fn wait(
    manager: &background::BackgroundTaskManager,
    ctx: ToolContext,
    params: BgInput,
) -> Result<ToolOutput> {
    let task_ids = resolve_task_ids(manager, &ctx, &params, "wait", true).await?;
    let requested_wait = params.max_wait_seconds.unwrap_or(DEFAULT_WAIT_SECONDS);
    let capped_wait = requested_wait.min(MAX_WAIT_SECONDS);
    let wait_duration = Duration::from_secs(capped_wait);
    // watch/delivery only updates notification settings and does not
    // block. Only the actual wait action owns foreground metadata.

    if task_ids.len() > 1 {
        let mode = params.wait_mode.as_deref().unwrap_or("any");
        let mode = if matches!(mode, "all" | "first_failure") {
            mode
        } else {
            "any"
        };
        let user_input = crate::wait_registry::user_input_arrived(&ctx.session_id);
        let polled = wait_many_polling(
            manager,
            &ctx.session_id,
            &task_ids,
            wait_duration,
            params
                .return_on_progress
                .unwrap_or_else(default_wait_return_on_progress),
            mode,
        );
        let (reason, tasks) = tokio::select! {
            result = polled => result?,
            _ = user_input, if capped_wait > 0 => {
                let mut tasks = Vec::new();
                for task_id in &task_ids {
                    if let Some(task) = manager.status(task_id).await {
                        tasks.push(task);
                    }
                }
                ("user_message".to_string(), tasks)
            }
        };
        let mut output = format!("Multi-task wait returned: {}\nMode: {}\n\n", reason, mode);
        if reason == "user_message" {
            output.push_str(USER_INPUT_WAIT_NOTE);
            output.push_str("\n\n");
        }
        for task in &tasks {
            output.push_str(&format!(
                "- {} · {} · {}\n",
                task.task_id,
                crate::message::background_task_display_label(
                    &task.tool_name,
                    task.display_name.as_deref()
                ),
                status_label(&task.status)
            ));
        }
        return Ok(ToolOutput::new(output)
            .with_title("bg wait multiple")
            .with_metadata(json!({
                "wait_reason": reason,
                "wait_mode": mode,
                "timed_out": reason == "timeout",
                "max_wait_seconds": capped_wait,
                "tasks": tasks.iter().map(|task| task_metadata(manager, task)).collect::<Vec<_>>(),
            })));
    }

    let Some(task_id) = task_ids.into_iter().next() else {
        return Err(anyhow::anyhow!(
            "Missing task_id; provide a task_id or use latest=true"
        ));
    };
    let current = manager.status(&task_id).await;
    let blocking = capped_wait > 0
        && current
            .as_ref()
            .is_some_and(|task| !is_terminal(&task.status));
    let wait_reason = current
        .as_ref()
        .map(task_wait_reason)
        .unwrap_or_else(|| "Waiting for background task".to_string());
    let wait_guard =
        blocking.then(|| crate::wait_registry::register(&ctx.session_id, &wait_reason));
    // This reply carries the result, so hold the separate model
    // delivery while it waits; one completion reaches the model once.
    let hold = DeliveryHold(
        (blocking && manager.hold_delivery(&task_id, &ctx.session_id).await)
            .then(|| task_id.clone()),
    );
    let user_input = crate::wait_registry::user_input_arrived(&ctx.session_id);
    let mut wait_result = tokio::select! {
        result = manager.wait(
            &task_id,
            wait_duration,
            params
                .return_on_progress
                .unwrap_or_else(default_wait_return_on_progress),
        ) => result,
        _ = user_input, if blocking => {
            drop(wait_guard);
            // The task keeps running; its completion must still reach the model.
            drop(hold);
            return Ok(user_input_wait_output(manager, &task_id).await);
        }
    };
    drop(wait_guard);
    wait_result = finish_wait_result(wait_result, hold.completion());
    match wait_result {
        Some(wait_result) => {
            let task = wait_result.task;
            let reason = wait_result.reason;
            let reason_str = wait_reason_label(reason);
            let mut output = match reason {
                background::BackgroundTaskWaitReason::AlreadyFinished => {
                    "Background task was already finished.\n\n".to_string()
                }
                background::BackgroundTaskWaitReason::Finished => {
                    "Background task finished.\n\n".to_string()
                }
                background::BackgroundTaskWaitReason::Progress => {
                    "Background task emitted a progress event.\n\n".to_string()
                }
                background::BackgroundTaskWaitReason::Checkpoint => {
                    "Background task emitted a checkpoint event.\n\n".to_string()
                }
                background::BackgroundTaskWaitReason::Stalled => {
                    "Background task stall watchdog fired: no output or progress for its stall window. The task is still running; inspect it and decide whether to keep waiting or cancel.\n\n".to_string()
                }
                background::BackgroundTaskWaitReason::Timeout => format!(
                    "No terminal event before max wait of {}s. Check again with `bg action=\"wait\" task_id=\"{}\"` or inspect status/output.\n\n",
                    capped_wait, task_id
                ),
            };
            output.push_str(&format_task_details(&task));
            if requested_wait > MAX_WAIT_SECONDS {
                output.push_str(&format!(
                    "Requested wait was capped from {}s to {}s.\n",
                    requested_wait, MAX_WAIT_SECONDS
                ));
            }

            let include_preview = params.include_output_preview.unwrap_or({
                matches!(task.status, BackgroundTaskStatus::Failed)
                    || matches!(reason, background::BackgroundTaskWaitReason::Finished)
            });
            let mut preview_meta = Value::Null;
            if include_preview && let Some(full_output) = manager.output(&task.task_id).await {
                let tail = Some(
                    params
                        .tail_lines
                        .or(params.lines)
                        .unwrap_or(DEFAULT_WAIT_PREVIEW_LINES),
                );
                let (preview, truncated) = output_preview(&full_output, tail);
                if !preview.trim().is_empty() {
                    output.push_str("\nOutput preview:\n```text\n");
                    output.push_str(&preview);
                    if !preview.ends_with('\n') {
                        output.push('\n');
                    }
                    output.push_str("```\n");
                }
                preview_meta = json!({
                    "tail_lines": tail,
                    "truncated": truncated,
                    "output_bytes": full_output.len(),
                });
            }

            let terminal = is_terminal(&task.status);
            let reply = ToolOutput::new(output)
                .with_title(format!("bg wait {}", task_id))
                .with_metadata(json!({
                    "task_id": task.task_id,
                    "task": task_metadata(manager, &task),
                    "display_name": task.display_name,
                    "status": status_label(&task.status),
                    "wait_reason": reason_str,
                    "timed_out": matches!(reason, background::BackgroundTaskWaitReason::Timeout),
                    "max_wait_seconds": capped_wait,
                    "return_on_progress": params.return_on_progress.unwrap_or_else(default_wait_return_on_progress),
                    "exit_code": task.exit_code,
                    "progress": task.progress,
                    "progress_event": wait_result.progress_event,
                    "event_record": wait_result.event_record,
                    "output_preview": preview_meta,
                }));
            if terminal {
                drop(hold.release().await);
            }
            Ok(reply)
        }
        None => Err(anyhow::anyhow!("Task not found: {}", task_id)),
    }
}
