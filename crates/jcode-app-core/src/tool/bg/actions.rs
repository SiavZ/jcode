// Purpose: Implement the bg Tool contract and its list, status, output, tail, cancel, cleanup and delivery actions.
// Invariants: The schema advertises one spelling per capability while execute still accepts legacy aliases, and wait is delegated to the wait module.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bg/actions.rs
// ├── crates/jcode-app-core/src/tool/bg.rs
// ├── crates/jcode-app-core/src/tool/bg/wait.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

#[async_trait]
impl Tool for BgTool {
    fn name(&self) -> &str {
        "bg"
    }

    fn description(&self) -> &str {
        "Manage background tasks. Prefer action='wait' over polling or sleeping."
    }

    fn parameters_schema(&self) -> Value {
        // Advertise one spelling per capability. `execute` still accepts the
        // unadvertised aliases (watch, subscribe, lines), an array
        // status_filter, and the rarely needed dry_run and graceful_timeout_ms,
        // so older transcripts and prompts keep working without every request
        // paying for them.
        let mut intent_schema = crate::tool::intent_schema_property();
        intent_schema["minLength"] = json!(1);
        intent_schema["pattern"] = json!("\\S");
        json!({
            "type": "object",
            "required": ["action", "intent"],
            "properties": {
                "intent": intent_schema,
                "action": {
                    "type": "string",
                    "enum": ["list", "status", "output", "tail", "cancel", "cleanup", "delivery", "wait"],
                    "description": "delivery sets notify/wake on a running task."
                },
                "task_id": { "type": "string", "description": "Omit with latest." },
                "task_ids": { "type": "array", "items": {"type":"string"}, "description": "Multi-task wait/status." },
                "latest": { "type": "boolean", "description": "Use the latest matching task." },
                "session_only": { "type": "boolean", "description": "Only this session's tasks." },
                "status_filter": {
                    "type": "string",
                    "enum": ["running", "completed", "failed", "superseded", "terminal"]
                },
                "max_age_hours": { "type": "integer", "description": "cleanup: default 24." },
                "notify": { "type": "boolean", "description": "delivery: default true." },
                "wake": { "type": "boolean", "description": "delivery: default notify." },
                "stall_wake_seconds": { "type": "integer", "description": "delivery: also wake after N seconds without output (min 30)." },
                "max_wait_seconds": { "type": "integer", "description": "wait: default 60, cap 3600, 0 checks without blocking." },
                "return_on_progress": { "type": "boolean", "description": "wait: also return on first progress event. Default true." },
                "wait_mode": { "type": "string", "enum": ["any", "all", "first_failure"], "description": "Multi-task wait. Default any." },
                "tail_lines": { "type": "integer", "description": "Last N lines for output/tail/wait preview." },
                "include_output_preview": { "type": "boolean", "description": "wait: include recent output. Failed tasks always do." }
            }
        })
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        Self::execute_with_manager(background::global(), input, ctx).await
    }
}

impl BgTool {
    pub(super) async fn execute_with_manager(
        manager: &background::BackgroundTaskManager,
        input: Value,
        ctx: ToolContext,
    ) -> Result<ToolOutput> {
        let params: BgInput = serde_json::from_value(input)?;
        let action = resolve_action(&params)?;

        match action.as_str() {
            "list" => {
                let tasks = filtered_tasks(manager, &ctx, &params, false).await;
                if tasks.is_empty() {
                    return Ok(ToolOutput::new("No matching background tasks found.")
                        .with_title("bg list"));
                }

                let mut output = String::from("Background Tasks:\n\n");
                output.push_str(&format!(
                    "{:<12} {:<28} {:<10} {:<12} {:<10} {:<28} {}\n",
                    "TASK_ID", "NAME", "TOOL", "STATUS", "DURATION", "PROGRESS", "SESSION"
                ));
                output.push_str(&"-".repeat(121));
                output.push('\n');

                for task in &tasks {
                    let duration = task
                        .duration_secs
                        .map(|d| format!("{:.1}s", d))
                        .unwrap_or_else(|| "running".to_string());
                    let progress = task
                        .progress
                        .as_ref()
                        .map(|progress| crate::background::format_progress_display(progress, 10))
                        .unwrap_or_else(|| "-".to_string());
                    let display_name = crate::message::background_task_display_label(
                        &task.tool_name,
                        task.display_name.as_deref(),
                    );
                    output.push_str(&format!(
                        "{:<12} {:<28} {:<10} {:<12} {:<10} {:<28} {}\n",
                        task.task_id,
                        crate::util::truncate_str(&display_name, 28),
                        task.tool_name,
                        if task.outcome_unknown() {
                            "unknown"
                        } else {
                            status_label(&task.status)
                        },
                        duration,
                        crate::util::truncate_str(&progress, 28),
                        &task.session_id[..8.min(task.session_id.len())]
                    ));
                }

                if tasks.iter().any(|task| task.outcome_unknown()) {
                    output.push_str("\nUnknown: no receipt. Check the workspace and logs before taking further action. Do not rerun these tasks.\n");
                }
                Ok(ToolOutput::new(output).with_title("bg list").with_metadata(json!({
                    "tasks": tasks.iter().map(|task| task_metadata(manager, task)).collect::<Vec<_>>(),
                    "count": tasks.len(),
                })))
            }

            "status" => {
                let task_ids = resolve_task_ids(manager, &ctx, &params, "status", true).await?;
                let mut tasks = Vec::new();
                let mut output = String::new();
                for task_id in task_ids {
                    let task = manager
                        .status(&task_id)
                        .await
                        .ok_or_else(|| anyhow::anyhow!("Task not found: {}", task_id))?;
                    if !output.is_empty() {
                        output.push_str("\n---\n");
                    }
                    let details = missing_receipt_notice(&ctx, &task)
                        .unwrap_or_else(|| format_task_details(&task));
                    output.push_str(&details);
                    if matches!(task.status, BackgroundTaskStatus::Failed)
                        && !task.outcome_unknown()
                    {
                        crate::logging::warn(&format!(
                            "[tool:bg] task {} ({}) failed in session {} exit_code={:?} error={}",
                            task.task_id,
                            task.tool_name,
                            task.session_id,
                            task.exit_code,
                            task.error.as_deref().unwrap_or("<none>")
                        ));
                    }
                    tasks.push(task);
                }
                Ok(ToolOutput::new(output).with_title("bg status").with_metadata(json!({
                    "tasks": tasks.iter().map(|task| task_metadata(manager, task)).collect::<Vec<_>>(),
                    "task": tasks.first().map(|task| task_metadata(manager, task)),
                })))
            }

            "output" | "tail" => {
                let task_id = resolve_task_ids(manager, &ctx, &params, "output", false)
                    .await?
                    .remove(0);
                let tail = if action == "tail" {
                    Some(
                        params
                            .tail_lines
                            .or(params.lines)
                            .unwrap_or(DEFAULT_TAIL_LINES),
                    )
                } else {
                    params.tail_lines.or(params.lines)
                };
                let output = manager.output(&task_id).await;
                let status = manager.status(&task_id).await;
                let notice = status
                    .as_ref()
                    .and_then(|task| missing_receipt_notice(&ctx, task));
                let output = match output {
                    Some(output) => output,
                    None if notice.is_some() => String::new(),
                    None => anyhow::bail!(
                        "Output not found for task: {}. Task may not exist or output file was deleted.",
                        task_id
                    ),
                };
                let (rendered, truncated) = output_preview(&output, tail);
                let rendered = if let Some(notice) = notice {
                    // Adopted tasks store the transport error in lieu of stdout.
                    // Keep any actual partial output, but not that synthetic reply.
                    if rendered.is_empty()
                        || status.as_ref().and_then(|s| s.error.as_deref()) == Some(output.as_str())
                    {
                        notice
                    } else {
                        format!("{notice}\n{rendered}")
                    }
                } else if let Some(ref info) = status
                    && info.status != crate::bus::BackgroundTaskStatus::Running
                {
                    let mut header = format!(
                        "[task {} · status: {}",
                        task_id,
                        format!("{:?}", info.status).to_lowercase()
                    );
                    if let Some(code) = info.exit_code {
                        header.push_str(&format!(" · exit: {}", code));
                    }
                    if let Some(ref err) = info.error {
                        header.push_str(&format!(" · error: {}", err));
                    }
                    header.push(']');
                    if rendered.is_empty() {
                        header
                    } else {
                        format!("{header}\n\n{rendered}")
                    }
                } else {
                    rendered
                };
                Ok(ToolOutput::new(rendered)
                    .with_title(format!("bg {} {}", action, task_id))
                    .with_metadata(json!({
                        "task_id": task_id,
                        "task": status.as_ref().map(|task| task_metadata(manager, task)),
                        "tail_lines": tail,
                        "truncated": truncated,
                        "output_bytes": output.len(),
                    })))
            }

            "cancel" => {
                let task_id = resolve_task_ids(manager, &ctx, &params, "cancel", false)
                    .await?
                    .remove(0);
                let grace = Duration::from_millis(params.graceful_timeout_ms.unwrap_or(400));
                match manager.cancel_with_grace(&task_id, grace).await? {
                    true => Ok(ToolOutput::new(format!("Task {} cancelled.", task_id))
                        .with_title(format!("bg cancel {}", task_id))
                        .with_metadata(json!({"task_id": task_id, "cancelled": true, "graceful_timeout_ms": grace.as_millis()}))),
                    false => Err(anyhow::anyhow!(
                        "Task {} not found or already completed.",
                        task_id
                    )),
                }
            }

            "cleanup" => {
                anyhow::ensure!(
                    !super::super::remote_exec::reserved_worker_scope(&ctx.session_id),
                    "Global background cleanup is unavailable in hosted sessions"
                );
                let max_age = params.max_age_hours.unwrap_or(24);
                let filter = parse_status_filter(params.status_filter.as_ref());
                let dry_run = params.dry_run.unwrap_or(false);
                let result = manager.cleanup_filtered(max_age, &filter, dry_run).await?;
                Ok(ToolOutput::new(format!(
                    "{} {} old task files (older than {} hours). Skipped {} running task file(s).",
                    if dry_run { "Would remove" } else { "Removed" },
                    result.removed_files,
                    max_age,
                    result.skipped_running_files
                ))
                .with_title("bg cleanup")
                .with_metadata(json!({
                    "removed_files": result.removed_files,
                    "matched_files": result.matched_files,
                    "skipped_running_files": result.skipped_running_files,
                    "dry_run": dry_run,
                    "max_age_hours": max_age,
                })))
            }

            "watch" | "delivery" | "subscribe" => {
                let task_id = resolve_task_ids(manager, &ctx, &params, "delivery", false)
                    .await?
                    .remove(0);
                let notify = params.notify.unwrap_or_else(default_watch_notify);
                let wake = params.wake.unwrap_or(notify);
                let stall_armed = match params.stall_wake_seconds {
                    Some(requested) => manager.arm_stall_watchdog(&task_id, requested).await,
                    None => None,
                };
                match manager.update_delivery(&task_id, notify, wake).await? {
                    Some(task) => {
                        let stall_line = match stall_armed {
                            Some(effective) => format!(
                                "\nStall watchdog: wake after {}s of no output/progress (resets on activity)",
                                effective
                            ),
                            None => String::new(),
                        };
                        Ok(ToolOutput::new(format!(
                            "Updated background task delivery for {}.\nStatus: {}\nNotify: {}\nWake: {}{}",
                            task_id,
                            status_label(&task.status),
                            task.notify,
                            task.wake,
                            stall_line
                        ))
                        .with_title(format!("bg delivery {}", task_id))
                        .with_metadata(json!({
                            "task_id": task.task_id,
                            "task": task_metadata(manager, &task),
                            "status": status_label(&task.status),
                            "notify": task.notify,
                            "wake": task.wake,
                            "stall_wake_seconds": stall_armed,
                        })))
                    }
                    None => Err(anyhow::anyhow!("Task not found: {}", task_id)),
                }
            }

            "wait" => wait::wait(manager, ctx, params).await,

            _ => Err(anyhow::anyhow!(
                "Unknown action: {}. Valid actions: list, status, output, tail, cancel, cleanup, delivery, wait",
                action
            )),
        }
    }
}
