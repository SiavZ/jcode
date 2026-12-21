// Purpose: Promote a running tool handle to a managed task with live output and completion delivery.
// Invariants: Own the handle before suspension, order output linking against new sources and publish only while holding the task claim.
// Outbound module/file tree:
// crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/elapsed_review.rs
// ├── crates/jcode-base/src/background/handoff.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background/claim_tests.rs
// ├── crates/jcode-base/src/background/handoff_exit_tests.rs
// ├── crates/jcode-base/src/background/live_output_tests.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/background/tests/cancellation.rs
// └── crates/jcode-base/src/background/tests/recovery.rs
use super::*;

impl BackgroundTaskManager {
    /// Adopt an already-spawned task as a background task.
    /// Used when the user moves a currently-executing tool to background via Alt+B.
    /// The `handle` is an already-running tokio task; we just register it for tracking
    /// and wire up completion notifications.
    pub async fn adopt(
        &self,
        tool_name: &str,
        session_id: &str,
        handle: JoinHandle<Result<jcode_tool_types::ToolOutput>>,
    ) -> BackgroundTaskInfo {
        self.adopt_with_options(tool_name, None, session_id, true, true, handle)
            .await
    }

    /// Adopt an already-spawned task as a background task, with explicit display
    /// name and delivery flags. Used both for user-initiated handoff (Alt+B) and
    /// for promoting a foreground command that exceeded its timeout but is still
    /// running, so it keeps running and surfaces as a background-task card.
    pub async fn adopt_with_options(
        &self,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
        notify: bool,
        wake: bool,
        handle: JoinHandle<Result<jcode_tool_types::ToolOutput>>,
    ) -> BackgroundTaskInfo {
        self.adopt_handoff(
            None,
            tool_name,
            display_name,
            session_id,
            notify,
            wake,
            handle,
        )
        .await
    }

    /// [`Self::adopt_with_options`] for a call run inside `handoff`'s scope:
    /// the call learns it was adopted, and cancelling the task also stops the
    /// detached child it waits on.
    #[expect(
        clippy::too_many_arguments,
        reason = "adopt_with_options plus the call's handoff state"
    )]
    pub async fn adopt_handoff(
        &self,
        handoff: Option<Arc<ToolHandoff>>,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
        notify: bool,
        wake: bool,
        handle: JoinHandle<Result<jcode_tool_types::ToolOutput>>,
    ) -> BackgroundTaskInfo {
        if let Some(handoff) = &handoff {
            handoff
                .handed_off
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let mut handle = model::AbortAdoptedTask(handle);
        // Reserve before the foreground caller can release its turn/tool guard.
        let runtime_activity = crate::runtime_activity::global()
            .enter_session(session_id)
            .await;
        let (notify, wake) = normalize_delivery(notify, wake);
        let task_id = Self::new_task_id(session_id);
        let output_path = self.output_dir.join(format!("{}.output", task_id));
        let status_path = self.output_dir.join(format!("{}.status.json", task_id));
        // As in `spawn_with_notify`: own the slot before any Running snapshot.
        let mut tasks = self.tasks.write().await;

        // Retain an output artifact before publishing the running task or
        // returning its ID. It links to the file a shell writes as it runs,
        // so the task shows live output; other work buffers its output until
        // completion, when the wrapper below replaces this file. Create it
        // before spawning that wrapper so a fast completion cannot be truncated.
        // A block, not `drop`: a borrowed guard stays in the future across the
        // status write's await otherwise, and the future must be Send.
        {
            let mut live_output = handoff
                .as_ref()
                .map(|handoff| lock_ignoring_poison(&handoff.output));
            let first_source = live_output
                .as_ref()
                .and_then(|output| output.sources.first());
            if first_source.is_none_or(|live| std::fs::hard_link(live, &output_path).is_err()) {
                let _ = std::fs::write(&output_path, "");
            }
            if let Some(output) = live_output.as_mut() {
                output.adopted = Some(output_path.clone());
            }
        }

        let initial_status = TaskStatusFile {
            task_id: task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name: display_name.clone(),
            session_id: session_id.to_string(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            error: None,
            started_at: chrono::Utc::now().to_rfc3339(),
            completed_at: None,
            duration_secs: None,
            pid: None,
            owner_pid: Some(std::process::id()),
            owner_instance: Some(model::process_instance_token().to_string()),
            detached: false,
            notify,
            wake,
            progress: None,
            event_history: Vec::new(),
            stall_wake_seconds: None,
        };
        self.write_status_file(&status_path, &initial_status).await;
        Self::publish_task_started_activity(
            &task_id,
            tool_name,
            display_name.as_deref(),
            session_id,
            notify,
        );

        let output_path_clone = output_path.clone();
        let status_path_clone = status_path.clone();
        let task_id_clone = task_id.clone();
        let tool_name_owned = tool_name.to_string();
        let session_id_owned = session_id.to_string();
        let started_at = Instant::now();
        let started_at_rfc3339 = initial_status.started_at.clone();
        let display_name_owned = initial_status.display_name.clone();
        let (delivery_flags_tx, delivery_flags_rx) = watch::channel((notify, wake));
        let status_updates = Arc::clone(&self.progress_updates);
        let held_deliveries = Arc::clone(&self.held_deliveries);
        let tasks_for_prune = Arc::clone(&self.tasks);
        let wrapper_handle = tokio::spawn(runtime_activity.scope(async move {
            let tool_result = (&mut handle.0).await.unwrap_or_else(|_| {
                Err(jcode_tool_types::UnknownToolOutcome::new(
                    "Background task stopped before returning a result.",
                )
                .into())
            });
            let duration_secs = started_at.elapsed().as_secs_f64();

            // A shell reports a nonzero or missing (signal) exit in `exit_code`
            // metadata; other tools (e.g. `bg` reporting someone else's failed
            // task) must not. `Some(None)`: no valid exit code.
            let failed_exit = |output: &jcode_tool_types::ToolOutput| {
                (tool_name_owned == "bash").then_some(())?;
                let value = output.metadata.as_ref()?.get("exit_code")?;
                (value.as_i64() != Some(0))
                    .then(|| value.as_i64().and_then(|code| i32::try_from(code).ok()))
            };
            let (status, exit_code, error, output_text) = match tool_result {
                Ok(output)
                    if tool_name_owned == "bash"
                        && output.metadata.as_ref().is_some_and(|meta| {
                            meta["timeout_promoted"] == true || meta["background"] == true
                        }) =>
                {
                    (
                        BackgroundTaskStatus::Failed,
                        None,
                        Some("Shell returned a background task instead of its exit status".into()),
                        output.output,
                    )
                }
                Ok(output) => match failed_exit(&output) {
                    Some(code) => (
                        BackgroundTaskStatus::Failed,
                        code,
                        Some(code.map_or_else(
                            || "Command terminated without a valid exit code".to_string(),
                            |code| format!("Command exited with code {code}"),
                        )),
                        output.output,
                    ),
                    None => (
                        BackgroundTaskStatus::Completed,
                        Some(0),
                        None,
                        output.output,
                    ),
                },
                Err(error) => {
                    // Keep the marker at the front, even through outer contexts.
                    let reason = match error.downcast_ref::<jcode_tool_types::UnknownToolOutcome>()
                    {
                        Some(unknown) => unknown.to_string(),
                        None => error.to_string(),
                    };
                    (
                        BackgroundTaskStatus::Failed,
                        None,
                        Some(reason.clone()),
                        reason,
                    )
                }
            };

            let status_for_commit = status.clone();
            let error_for_commit = error.clone();
            let completion = tokio::spawn(async move {
                let status = status_for_commit;
                let error = error_for_commit;
                let status_guard = status_updates.lock().await;
                // Keep output replacement and terminal publication in the same owned job.
                replace_file(&output_path_clone, &output_text).await;
                let (notify_flag, wake_flag) = *delivery_flags_rx.borrow();
                let prior_status = tokio::fs::read_to_string(&status_path_clone)
                    .await
                    .ok()
                    .and_then(|content| serde_json::from_str::<TaskStatusFile>(&content).ok());
                if prior_status
                    .as_ref()
                    .is_some_and(|status| status.status != BackgroundTaskStatus::Running)
                {
                    return;
                }
                let prior_progress = prior_status
                    .as_ref()
                    .and_then(|status| status.progress.clone());
                let prior_event_history = prior_status
                    .map(|status| status.event_history)
                    .unwrap_or_default();

                let mut final_status = TaskStatusFile {
                    task_id: task_id_clone.clone(),
                    tool_name: tool_name_owned.clone(),
                    display_name: display_name_owned.clone(),
                    session_id: session_id_owned.clone(),
                    status: status.clone(),
                    exit_code,
                    error: error.clone(),
                    started_at: started_at_rfc3339,
                    completed_at: Some(chrono::Utc::now().to_rfc3339()),
                    duration_secs: Some(duration_secs),
                    pid: None,
                    owner_pid: Some(std::process::id()),
                    owner_instance: Some(model::process_instance_token().to_string()),
                    detached: false,
                    notify: notify_flag,
                    wake: wake_flag,
                    progress: prior_progress,
                    event_history: prior_event_history,
                    stall_wake_seconds: None,
                };
                // The task ID acknowledges admission, not the eventual workspace
                // effect. Notify the user but never start another autonomous turn.
                if final_status.outcome_unknown() {
                    final_status.wake = false;
                }
                let wake_flag = final_status.wake;
                push_task_event(
                    &mut final_status,
                    terminal_event_record(status.clone(), exit_code, error.as_deref()),
                );
                let published_wake = held_wake(&held_deliveries, &final_status, wake_flag);
                if let Ok(json) = serde_json::to_string_pretty(&final_status) {
                    replace_file(&status_path_clone, json).await;
                }

                drop(status_guard);

                let output_preview = final_status.completion_preview(output_text);

                // Same claim as `spawn_with_notify`: the remover delivers.
                let mut tasks = tasks_for_prune.write().await;
                if tasks.remove(&task_id_clone).is_some() {
                    Bus::global().publish(BusEvent::BackgroundTaskCompleted(
                        BackgroundTaskCompleted {
                            task_id: task_id_clone,
                            tool_name: tool_name_owned,
                            display_name: display_name_owned,
                            session_id: session_id_owned,
                            status: status.clone(),
                            exit_code,
                            output_preview,
                            output_file: output_path_clone,
                            duration_secs,
                            notify: notify_flag,
                            wake: published_wake,
                        },
                    ));
                }
            });
            if let Err(error) = completion.await {
                crate::logging::warn(&format!(
                    "Background completion transaction failed: {error}"
                ));
            }
            Ok(TaskResult {
                exit_code,
                error,
                status: Some(status),
            })
        }));

        let running_task = RunningTask {
            task_id: task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name: None,
            session_id: session_id.to_string(),
            status_path: status_path.clone(),
            started_at,
            started_at_rfc3339: initial_status.started_at.clone(),
            delivery_flags: delivery_flags_tx,
            handle: wrapper_handle,
            handoff,
        };

        tasks.insert(task_id.clone(), running_task);
        drop(tasks);
        self.arm_elapsed_review(tool_name, &task_id);

        BackgroundTaskInfo {
            task_id,
            output_file: output_path,
            status_file: status_path,
        }
    }
}
