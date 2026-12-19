// Purpose: Reserve task files, register detached tools and spawn managed futures with delivery preferences.
// Invariants: Publish start activity even for silent work and claim the live entry before publishing completion.
// Outbound module/file tree:
// crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/elapsed_review.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background/claim_tests.rs
// ├── crates/jcode-base/src/background/elapsed_review.rs
// ├── crates/jcode-base/src/background/responsiveness_tests.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/background/tests/cancellation.rs
// ├── crates/jcode-base/src/background/tests/progress.rs
// ├── crates/jcode-base/src/background/tests/recovery.rs
// └── crates/jcode-base/src/background/transaction_tests.rs
use super::*;

/// A mirrored id comes from another process and becomes a file name.
fn is_mirrorable_task_id(task_id: &str) -> bool {
    !task_id.is_empty()
        && task_id.len() <= 64
        && task_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn read_status_file_sync(path: &std::path::Path) -> Option<TaskStatusFile> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// [`replace_file`] for callers that cannot await: other processes read these
/// files, so publish them by rename rather than in place.
fn write_status_file_sync(path: &std::path::Path, status: &TaskStatusFile) {
    let Ok(json) = serde_json::to_string_pretty(status) else {
        return;
    };
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.mirror.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    if std::fs::write(&tmp, json).is_err() || std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

impl BackgroundTaskManager {
    /// Mirror a task another runtime owns into the rows `bg` lists.
    ///
    /// Claude Code runs its own `run_in_background` shells and delivers their
    /// results to its own model, so jcode drives no future and publishes no
    /// lifecycle events here: the owner already does both. Without the row the
    /// agent cannot see work the TUI and T3 are already told about. Returns
    /// whether a row was written. Synchronous, because the owner observes its
    /// child's snapshots outside async context, including while dropping it.
    pub fn mirror_external_task(
        &self,
        task_id: &str,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
    ) -> bool {
        if !is_mirrorable_task_id(task_id) {
            crate::logging::debug(&format!(
                "Not mirroring background task with unusable id {task_id:?}"
            ));
            return false;
        }
        let status_path = self.status_path_for(task_id);
        // Never clobber a row someone else owns.
        if status_path.exists() {
            return false;
        }
        let status = TaskStatusFile {
            task_id: task_id.to_string(),
            tool_name: tool_name.to_string(),
            display_name,
            session_id: session_id.to_string(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            error: None,
            started_at: chrono::Utc::now().to_rfc3339(),
            completed_at: None,
            duration_secs: None,
            pid: None,
            // The owning child dies with this process, so a later process may
            // settle a leftover Running row as orphaned.
            owner_pid: Some(std::process::id()),
            owner_instance: Some(model::process_instance_token().to_string()),
            detached: false,
            notify: true,
            // The owner delivers the result to its own model.
            wake: false,
            progress: None,
            event_history: Vec::new(),
            stall_wake_seconds: None,
        };
        write_status_file_sync(&status_path, &status);
        true
    }

    /// Settle a row from [`Self::mirror_external_task`]. The owner publishes
    /// its own completion event, so this only persists the outcome.
    pub fn settle_mirrored_task(
        &self,
        task_id: &str,
        failed: bool,
        summary: &str,
        duration_secs: f64,
    ) {
        let status_path = self.status_path_for(task_id);
        let Some(mut status) = read_status_file_sync(&status_path) else {
            return;
        };
        // A task jcode runs itself settles through its own future.
        if status.status != BackgroundTaskStatus::Running
            || status.detached
            || status.pid.is_some()
            || self.is_live_task(task_id)
        {
            return;
        }
        let final_status = if failed {
            BackgroundTaskStatus::Failed
        } else {
            BackgroundTaskStatus::Completed
        };
        let error = failed.then(|| match summary.trim() {
            "" => "Background task failed".to_string(),
            summary => summary.to_string(),
        });
        status.status = final_status.clone();
        status.completed_at = Some(chrono::Utc::now().to_rfc3339());
        status.duration_secs = Some(duration_secs);
        status.error = error.clone();
        push_task_event(
            &mut status,
            terminal_event_record(final_status, None, error.as_deref()),
        );
        write_status_file_sync(&status_path, &status);
    }

    pub fn reserve_task_info(&self) -> BackgroundTaskInfo {
        let task_id = Self::generate_task_id();
        let output_file = self.output_path_for(&task_id);
        let status_file = self.status_path_for(&task_id);
        BackgroundTaskInfo {
            task_id,
            output_file,
            status_file,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Detached task registration mirrors persisted status fields and existing call sites"
    )]
    pub async fn register_detached_task(
        &self,
        info: &BackgroundTaskInfo,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
        pid: u32,
        started_at: &str,
        notify: bool,
        wake: bool,
    ) {
        let (notify, wake) = normalize_delivery(notify, wake);
        let status = TaskStatusFile {
            task_id: info.task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name,
            session_id: session_id.to_string(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            error: None,
            started_at: started_at.to_string(),
            completed_at: None,
            duration_secs: None,
            pid: Some(pid),
            // Detached processes outlive this server, so no in-process owner:
            // reconciliation must never clobber them.
            owner_pid: None,
            owner_instance: None,
            detached: true,
            notify,
            wake,
            progress: None,
            event_history: Vec::new(),
            stall_wake_seconds: None,
        };
        self.write_status_file(&info.status_file, &status).await;
        self.arm_elapsed_review(tool_name, &info.task_id);
        Self::publish_task_started_activity(
            &info.task_id,
            tool_name,
            status.display_name.as_deref(),
            session_id,
            notify,
        );
    }

    /// Spawn a background task
    ///
    /// The `execute_fn` receives the output file path and should write output there.
    /// It returns a TaskResult with exit code and optional error.
    pub async fn spawn<F, Fut>(
        &self,
        tool_name: &str,
        session_id: &str,
        execute_fn: F,
    ) -> BackgroundTaskInfo
    where
        F: FnOnce(PathBuf) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<TaskResult>> + Send,
    {
        self.spawn_with_notify(tool_name, None, session_id, true, true, execute_fn)
            .await
    }

    /// Spawn a background task with explicit notify flag
    pub async fn spawn_with_notify<F, Fut>(
        &self,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
        notify: bool,
        wake: bool,
        execute_fn: F,
    ) -> BackgroundTaskInfo
    where
        F: FnOnce(PathBuf) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<TaskResult>> + Send,
    {
        let runtime_activity = crate::runtime_activity::global()
            .enter_session(session_id)
            .await;
        let (notify, wake) = normalize_delivery(notify, wake);
        let task_id = Self::generate_task_id();
        let output_path = self.output_dir.join(format!("{}.output", task_id));
        let status_path = self.output_dir.join(format!("{}.status.json", task_id));
        let started_at_rfc3339 = chrono::Utc::now().to_rfc3339();
        // Own the live-map slot before the first Running snapshot: a caller
        // cancelled after it can no longer leave a Running file with no owner.
        let mut tasks = self.tasks.write().await;

        // Write initial status file
        let initial_status = TaskStatusFile {
            task_id: task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name: display_name.clone(),
            session_id: session_id.to_string(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            error: None,
            started_at: started_at_rfc3339.clone(),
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
        if let Ok(json) = serde_json::to_string_pretty(&initial_status) {
            let _ = std::fs::write(&status_path, json);
        }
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
        let display_name_owned = display_name.clone();
        let session_id_owned = session_id.to_string();
        let started_at = Instant::now();
        let started_at_rfc3339_for_task = started_at_rfc3339.clone();
        let (delivery_flags_tx, delivery_flags_rx) = watch::channel((notify, wake));
        let status_updates = Arc::clone(&self.progress_updates);
        let held_deliveries = Arc::clone(&self.held_deliveries);
        let tasks_for_prune = Arc::clone(&self.tasks);

        // Spawn the background task
        let handle = tokio::spawn(runtime_activity.scope(async move {
            let result = execute_fn(output_path_clone.clone()).await;

            let duration_secs = started_at.elapsed().as_secs_f64();
            let (status, exit_code, error) = match &result {
                Ok(task_result) => {
                    let status = task_result.status.clone().unwrap_or_else(|| {
                        if task_result.error.is_some() {
                            BackgroundTaskStatus::Failed
                        } else {
                            BackgroundTaskStatus::Completed
                        }
                    });
                    (status, task_result.exit_code, task_result.error.clone())
                }
                Err(e) => (BackgroundTaskStatus::Failed, None, Some(e.to_string())),
            };

            let completion = tokio::spawn(async move {
                let status_guard = status_updates.lock().await;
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

                // Update status file
                let mut final_status = TaskStatusFile {
                    task_id: task_id_clone.clone(),
                    tool_name: tool_name_owned.clone(),
                    display_name: display_name_owned.clone(),
                    session_id: session_id_owned.clone(),
                    status: status.clone(),
                    exit_code,
                    error: error.clone(),
                    started_at: started_at_rfc3339_for_task,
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
                push_task_event(
                    &mut final_status,
                    terminal_event_record(status.clone(), exit_code, error.as_deref()),
                );
                let published_wake = held_wake(&held_deliveries, &final_status, wake_flag);
                if let Ok(json) = serde_json::to_string_pretty(&final_status) {
                    replace_file(&status_path_clone, json).await;
                }

                drop(status_guard);

                // Read output preview for notification
                let output_preview = tokio::fs::read_to_string(&output_path_clone)
                    .await
                    .map(|s| {
                        if s.len() > 500 {
                            format!("{}...", crate::util::truncate_str(&s, 500))
                        } else {
                            s
                        }
                    })
                    .unwrap_or_default();

                // Drop this task from the live map only after its terminal status is
                // persisted: "in the live map while the status file says Running"
                // must mean "a task future is actually executing", which the
                // run_plan duplicate-driver guard and self-dev build reconciliation
                // rely on. Whoever removes the entry delivers the completion; a
                // cancel or reload that removed it first owns delivery instead.
                // Hold the map through publication so a reload cannot drain the
                // task between the claim and the event.
                let mut tasks = tasks_for_prune.write().await;
                if tasks.remove(&task_id_clone).is_some() {
                    Bus::global().publish(BusEvent::BackgroundTaskCompleted(
                        BackgroundTaskCompleted {
                            task_id: task_id_clone,
                            tool_name: tool_name_owned,
                            display_name: display_name_owned,
                            session_id: session_id_owned,
                            status,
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
            result
        }));

        // Track the running task
        let running_task = RunningTask {
            task_id: task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name,
            session_id: session_id.to_string(),
            status_path: status_path.clone(),
            started_at,
            started_at_rfc3339,
            delivery_flags: delivery_flags_tx,
            handle,
            handoff: None,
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
