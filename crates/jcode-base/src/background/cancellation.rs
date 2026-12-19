// Purpose: Cancel session-owned live and detached tasks with a bounded termination grace period.
// Invariants: Verify ownership before a scoped stop, recheck status after waiting and preserve a completion that won the race.
// Outbound module/file tree:
// crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/handoff.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/cancellation.rs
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

impl BackgroundTaskManager {
    /// Read immutable task ownership without settling it or publishing completion.
    pub async fn task_belongs_to_session(&self, task_id: &str, session_id: &str) -> bool {
        if std::path::Path::new(task_id)
            .file_name()
            .and_then(|name| name.to_str())
            != Some(task_id)
        {
            return false;
        }
        let _status_guard = self.progress_updates.lock().await;
        self.read_status_file(&self.status_path_for(task_id))
            .await
            .is_some_and(|status| status.session_id == session_id)
    }

    pub async fn cancel_for_session(&self, task_id: &str, session_id: &str) -> Result<bool> {
        anyhow::ensure!(
            self.task_belongs_to_session(task_id, session_id).await,
            "No background task {task_id} in this session"
        );
        self.cancel(task_id).await
    }

    /// Cancel a running task
    pub async fn cancel(&self, task_id: &str) -> Result<bool> {
        self.cancel_with_grace(task_id, std::time::Duration::from_millis(400))
            .await
    }

    /// Cancel a running task, allowing detached processes a configurable grace period
    /// between TERM and KILL on Unix.
    pub async fn cancel_with_grace(
        &self,
        task_id: &str,
        graceful_timeout: std::time::Duration,
    ) -> Result<bool> {
        let owner = self.clone();
        let task_id = task_id.to_owned();
        tokio::spawn(async move {
            owner
                .cancel_with_grace_owned(&task_id, graceful_timeout)
                .await
        })
        .await?
    }

    async fn cancel_with_grace_owned(
        &self,
        task_id: &str,
        _graceful_timeout: std::time::Duration,
    ) -> Result<bool> {
        let task = {
            // A saved result still belongs to its completion publisher, which
            // claims the live-map entry once it has read the output.
            let _status_guard = self.progress_updates.lock().await;
            if self
                .read_status_file(&self.status_path_for(task_id))
                .await
                .is_some_and(|status| status.status != BackgroundTaskStatus::Running)
            {
                return Ok(false);
            }
            self.tasks.write().await.remove(task_id)
        };
        // Never hold the map or status lock while awaiting the task: completion
        // needs both locks before it can exit.
        if let Some(mut task) = task {
            // Read before the abort: dropping the call untracks its shells.
            let pids = match &task.handoff {
                Some(handoff) => handoff.pids(),
                None => Vec::new(),
            };
            task.handle.abort();
            if (&mut task.handle).await.is_err() {
                Self::terminate_detached_groups(&pids, _graceful_timeout).await;
                for pid in pids {
                    // Its waiter dropped the child unreaped; do not leave a zombie.
                    if let Err(error) = crate::platform::try_reap_child_process(pid) {
                        crate::logging::debug(&format!(
                            "Cannot reap cancelled background process: {error}"
                        ));
                    }
                }
            }
            let _status_guard = self.progress_updates.lock().await;
            // The task's independent completion job can still persist its real
            // result after the check above, but this cancel removed the entry,
            // so that job will not publish. Keep the result and publish it
            // once, with the task's own delivery.
            if let Some(status) = self.read_status_file(&task.status_path).await
                && status.status != BackgroundTaskStatus::Running
            {
                self.publish_completion(&status, status.wake).await;
                return Ok(false);
            }

            // Update status file
            let (notify_flag, wake_flag) = *task.delivery_flags.borrow();
            let mut final_status = TaskStatusFile {
                task_id: task.task_id,
                tool_name: task.tool_name,
                display_name: task.display_name,
                session_id: task.session_id,
                status: BackgroundTaskStatus::Failed,
                exit_code: None,
                error: Some("Cancelled by user".to_string()),
                started_at: task.started_at_rfc3339,
                completed_at: Some(chrono::Utc::now().to_rfc3339()),
                duration_secs: Some(task.started_at.elapsed().as_secs_f64()),
                pid: None,
                owner_pid: Some(std::process::id()),
                owner_instance: Some(model::process_instance_token().to_string()),
                detached: false,
                notify: notify_flag,
                wake: wake_flag,
                progress: None,
                event_history: Vec::new(),
                stall_wake_seconds: None,
            };
            let event_status = final_status.status.clone();
            let event_exit_code = final_status.exit_code;
            let event_error = final_status.error.clone();
            push_task_event(
                &mut final_status,
                terminal_event_record(event_status, event_exit_code, event_error.as_deref()),
            );
            if let Ok(json) = serde_json::to_string_pretty(&final_status) {
                replace_file(&task.status_path, json).await;
            }
            self.publish_completion(&final_status, false).await;

            Ok(true)
        } else {
            let status_path = self.status_path_for(task_id);
            let Some(status) = self.read_status_file(&status_path).await else {
                return Ok(false);
            };
            // Settles (and publishes) a detached task that already exited.
            let status = self
                .finalize_detached_status_if_needed(status, &status_path)
                .await;
            if status.status != BackgroundTaskStatus::Running || !status.detached {
                return Ok(false);
            }

            let _status_guard = self.progress_updates.lock().await;
            let Some(mut status) = self.read_status_file(&status_path).await else {
                return Ok(false);
            };
            if status.status != BackgroundTaskStatus::Running {
                return Ok(false);
            }
            let Some(pid) = status.pid else {
                return Ok(false);
            };

            #[cfg(unix)]
            if let Err(error) = crate::platform::signal_detached_process_group(pid, libc::SIGTERM) {
                crate::logging::debug(&format!(
                    "Detached task {task_id} TERM signal failed: {error}"
                ));
            }
            #[cfg(windows)]
            if let Err(error) = crate::platform::signal_detached_process_group(pid, 0) {
                crate::logging::debug(&format!(
                    "Detached task {task_id} termination failed: {error}"
                ));
            }
            drop(_status_guard);
            #[cfg(unix)]
            tokio::time::sleep(_graceful_timeout).await;

            let _status_guard = self.progress_updates.lock().await;
            let Some(latest) = self.read_status_file(&status_path).await else {
                return Ok(false);
            };
            if latest.status != BackgroundTaskStatus::Running
                || !latest.detached
                || latest.task_id != status.task_id
                || latest.pid != Some(pid)
                || latest.started_at != status.started_at
                || latest.owner_pid != status.owner_pid
                || latest.owner_instance != status.owner_instance
            {
                return Ok(false);
            }
            status = latest;
            #[cfg(unix)]
            if crate::platform::signal_detached_process_group(pid, 0).is_ok()
                && let Err(error) =
                    crate::platform::signal_detached_process_group(pid, libc::SIGKILL)
            {
                crate::logging::warn(&format!(
                    "Detached task {task_id} KILL signal failed: {error}"
                ));
            }

            let completed_at = Utc::now();
            status.status = BackgroundTaskStatus::Failed;
            status.exit_code = None;
            status.error = Some("Cancelled by user".to_string());
            status.completed_at = Some(completed_at.to_rfc3339());
            status.duration_secs = Self::status_duration_secs(&status.started_at, completed_at);
            let event_status = status.status.clone();
            let event_exit_code = status.exit_code;
            let event_error = status.error.clone();
            push_task_event(
                &mut status,
                terminal_event_record(event_status, event_exit_code, event_error.as_deref()),
            );
            self.write_status_file(&status_path, &status).await;
            self.publish_completion(&status, false).await;
            Ok(true)
        }
    }
}
