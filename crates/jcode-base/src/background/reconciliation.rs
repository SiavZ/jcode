// Purpose: Reap detached tasks, settle orphans and serialize progress and delivery updates.
// Invariants: Re-read status before committing, retain progress high-water marks and queue startup completions for resume.
// Outbound module/file tree:
// crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/delivery.rs
// └── crates/jcode-base/src/background/status.rs
use super::*;

impl BackgroundTaskManager {
    pub(super) async fn finalize_detached_status_if_needed_owned(
        &self,
        status: TaskStatusFile,
        status_path: &std::path::Path,
    ) -> TaskStatusFile {
        if status.status != BackgroundTaskStatus::Running
            || !status.detached
            || status.pid.is_none()
        {
            return status;
        }
        // Settle from a fresh read under the status lock, so a concurrent
        // cancel or finalizer cannot publish this completion a second time.
        let mut status_guard = Some(self.progress_updates.lock().await);
        let Some(mut status) = self.read_status_file(status_path).await else {
            return status;
        };
        if status.status != BackgroundTaskStatus::Running || !status.detached {
            return status;
        }
        let Some(pid) = status.pid else {
            return status;
        };

        let reaped_exit =
            status
                .exit_code
                .or_else(|| match crate::platform::try_reap_child_process(pid) {
                    Ok(exit) => exit,
                    Err(error) => {
                        crate::logging::debug(&format!(
                            "Cannot reap detached background process: {error}"
                        ));
                        None
                    }
                });

        if reaped_exit.is_none() && crate::platform::is_process_running(pid) {
            return status;
        }

        // A reaped exit is consumed; persist it before another reader can finalize.
        let exit_is_shared = if reaped_exit.is_some() && status.exit_code != reaped_exit {
            status.exit_code = reaped_exit;
            self.write_status_file(status_path, &status).await;
            self.read_status_file(status_path)
                .await
                .is_some_and(|saved| saved.exit_code == reaped_exit)
        } else {
            true
        };
        if exit_is_shared {
            drop(status_guard.take());
        }
        let output = match fs::read_to_string(self.output_path_for(&status.task_id)).await {
            Ok(output) => output,
            Err(error) => {
                crate::logging::debug(&format!("Cannot read detached background output: {error}"));
                String::new()
            }
        };
        if status_guard.is_none() {
            status_guard = Some(self.progress_updates.lock().await);
        }
        let Some(latest) = self.read_status_file(status_path).await else {
            return status;
        };
        if latest.status != BackgroundTaskStatus::Running
            || latest.detached != status.detached
            || latest.task_id != status.task_id
            || latest.pid != status.pid
            || latest.started_at != status.started_at
            || latest.owner_pid != status.owner_pid
            || latest.owner_instance != status.owner_instance
        {
            return latest;
        }
        status = latest;
        let exit_code = reaped_exit
            .or(status.exit_code)
            .or_else(|| Self::parse_exit_code_from_output(&output));
        let completed_at = Utc::now();
        let duration_secs = Self::status_duration_secs(&status.started_at, completed_at);
        let final_status = if matches!(exit_code, Some(0)) {
            BackgroundTaskStatus::Completed
        } else {
            BackgroundTaskStatus::Failed
        };
        let final_error = if matches!(final_status, BackgroundTaskStatus::Failed) {
            Some(match exit_code {
                Some(code) => format!("Command exited with code {}", code),
                None => "Detached command exited without a readable exit code".to_string(),
            })
        } else {
            None
        };

        status.status = final_status.clone();
        status.exit_code = exit_code;
        status.error = final_error.clone();
        status.completed_at = Some(completed_at.to_rfc3339());
        status.duration_secs = duration_secs;
        status.pid = Some(pid);
        push_task_event(
            &mut status,
            terminal_event_record(final_status.clone(), exit_code, final_error.as_deref()),
        );

        self.write_status_file(status_path, &status).await;
        self.publish_completion_with_output(&status, status.wake, &output);
        drop(status_guard);

        status
    }

    pub(super) async fn finalize_orphaned_status_if_needed_owned(
        &self,
        mut status: TaskStatusFile,
        status_path: &std::path::Path,
    ) -> TaskStatusFile {
        if !Self::status_is_reconcilable_orphan(&status) {
            return status;
        }
        // Belt and braces: never rewrite a task this process is executing.
        if self.is_live_task(&status.task_id) {
            return status;
        }

        let output = match fs::read_to_string(self.output_path_for(&status.task_id)).await {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                crate::logging::warn(&format!(
                    "Cannot read background completion output for {}: {error}",
                    status.task_id
                ));
                String::new()
            }
        };
        let _status_guard = self.progress_updates.lock().await;
        let previous = status;
        status = match self.read_status_file(status_path).await {
            Some(status) => status,
            None => return previous,
        };
        if !Self::status_is_reconcilable_orphan(&status)
            || self.is_live_task(&status.task_id)
            || status.task_id != previous.task_id
            || status.detached != previous.detached
            || status.pid != previous.pid
            || status.started_at != previous.started_at
            || status.owner_pid != previous.owner_pid
            || status.owner_instance != previous.owner_instance
        {
            return status;
        }
        let completed_at = Utc::now();
        let duration_secs = Self::status_duration_secs(&status.started_at, completed_at);
        let error =
            "Task orphaned: the owning server process exited (reloaded or crashed) before the task finished"
                .to_string();
        status.status = BackgroundTaskStatus::Failed;
        status.exit_code = None;
        status.error = Some(error.clone());
        status.completed_at = Some(completed_at.to_rfc3339());
        status.duration_secs = duration_secs;
        push_task_event(
            &mut status,
            terminal_event_record(BackgroundTaskStatus::Failed, None, Some(&error)),
        );
        self.write_status_file(status_path, &status).await;
        // Until the startup sweep is done, no session has resumed, so a bus
        // event reaches no client and no T3 relay: hand it to the resume
        // drain, like a reload-interrupted task. A later orphan (its owner
        // died after startup) may belong to a session already resumed here.
        if self.startup_sweep.initialized() {
            self.publish_completion_with_output(&status, status.wake, &output);
        } else if status.notify || status.wake {
            let completion = self.completion_event_from_output(&status, status.wake, &output);
            self.append_pending_completions(vec![completion]).await;
        }

        status
    }

    pub(super) async fn update_progress_with_event_kind_owned(
        &self,
        task_id: &str,
        progress: BackgroundTaskProgress,
        event_kind: BackgroundTaskEventKind,
    ) -> Result<Option<TaskStatusFile>> {
        let _progress_update_guard = self.progress_updates.lock().await;
        let status_path = self.status_path_for(task_id);
        let Some(mut status) = self.read_status_file(&status_path).await else {
            return Ok(None);
        };
        // A late progress line (read after the task settled) must not flip a
        // finished row back to Running.
        if status.status != BackgroundTaskStatus::Running {
            return Ok(Some(status));
        }

        let mut progress = progress.normalize();
        if let Some(existing) = status.progress.as_ref() {
            if progress_equivalent(existing, &progress) {
                return Ok(Some(status));
            }

            // A determinate bar represents progress through the whole task. A
            // lower later value would make that representation knowingly
            // inconsistent, regardless of whether it was explicitly reported
            // or inferred from output. Keep the last trustworthy high-water
            // mark instead of allowing the UI to move backwards.
            if let (Some(existing_percent), Some(new_percent)) =
                (existing.percent, progress.percent)
                && new_percent < existing_percent
            {
                return Ok(Some(status));
            }

            let existing_is_more_determinate = existing.percent.is_some()
                || matches!((existing.current, existing.total), (_, Some(total)) if total > 0);
            let new_is_less_determinate = progress.percent.is_none()
                && !matches!((progress.current, progress.total), (_, Some(total)) if total > 0);
            if existing_is_more_determinate && new_is_less_determinate {
                // Preserve the measurable high-water mark while still allowing
                // a new checkpoint/phase message to reach status and clients.
                progress.kind = existing.kind.clone();
                progress.percent = existing.percent;
                progress.current = existing.current;
                progress.total = existing.total;
                if progress.unit.is_none() {
                    progress.unit.clone_from(&existing.unit);
                }
            }
        }

        status.progress = Some(progress.clone());
        push_task_event(
            &mut status,
            progress_event_record(event_kind, progress.clone()),
        );
        self.write_status_file(&status_path, &status).await;

        Bus::global().publish(BusEvent::BackgroundTaskProgress(
            BackgroundTaskProgressEvent {
                task_id: status.task_id.clone(),
                tool_name: status.tool_name.clone(),
                display_name: status.display_name.clone(),
                session_id: status.session_id.clone(),
                progress,
            },
        ));

        Ok(Some(status))
    }

    pub(super) async fn update_delivery_owned(
        &self,
        task_id: &str,
        notify: bool,
        wake: bool,
    ) -> Result<Option<TaskStatusFile>> {
        let _status_guard = self.progress_updates.lock().await;
        let (notify, wake) = normalize_delivery(notify, wake);
        let status_path = self.status_path_for(task_id);
        let Some(mut status) = self.read_status_file(&status_path).await else {
            return Ok(None);
        };
        status.notify = notify;
        status.wake = wake;
        let event_status = status.status.clone();
        let event_exit_code = status.exit_code;
        let event_progress = status.progress.clone();
        push_task_event(
            &mut status,
            BackgroundTaskEventRecord {
                kind: BackgroundTaskEventKind::DeliveryUpdated,
                timestamp: Utc::now().to_rfc3339(),
                message: Some(format!("notify={}, wake={}", notify, wake)),
                status: Some(event_status),
                exit_code: event_exit_code,
                progress: event_progress,
            },
        );
        if let Some(task) = self.tasks.read().await.get(task_id) {
            task.delivery_flags.send_replace((notify, wake));
        }
        self.write_status_file(&status_path, &status).await;

        Ok(Some(status))
    }
    /// Publish a settled task's completion. Like Claude Code's TaskStop, a
    /// stop someone asked for passes `wake: false` so it never wakes the model.
    pub(super) async fn completion_event(
        &self,
        status: &TaskStatusFile,
        wake: bool,
    ) -> BackgroundTaskCompleted {
        let output = match fs::read_to_string(self.output_path_for(&status.task_id)).await {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                crate::logging::warn(&format!(
                    "Cannot read background completion output for {}: {error}",
                    status.task_id
                ));
                String::new()
            }
        };
        self.completion_event_from_output(status, wake, &output)
    }

    fn completion_event_from_output(
        &self,
        status: &TaskStatusFile,
        wake: bool,
        output: &str,
    ) -> BackgroundTaskCompleted {
        let output_file = self.output_path_for(&status.task_id);
        let output = if output.is_empty() {
            status.error.as_deref().unwrap_or("")
        } else {
            output
        };
        let output_preview = if output.len() > 500 {
            format!("{}...", crate::util::truncate_str(output, 500))
        } else {
            output.to_string()
        };
        BackgroundTaskCompleted {
            task_id: status.task_id.clone(),
            tool_name: status.tool_name.clone(),
            display_name: status.display_name.clone(),
            session_id: status.session_id.clone(),
            status: status.status.clone(),
            exit_code: status.exit_code,
            output_preview,
            output_file,
            duration_secs: status.duration_secs.unwrap_or(0.0),
            notify: status.notify,
            wake,
        }
    }

    pub(super) async fn publish_completion(&self, status: &TaskStatusFile, wake: bool) {
        let output = match fs::read_to_string(self.output_path_for(&status.task_id)).await {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                crate::logging::warn(&format!(
                    "Cannot read background completion output for {}: {error}",
                    status.task_id
                ));
                String::new()
            }
        };
        self.publish_completion_with_output(status, wake, &output);
    }

    fn publish_completion_with_output(&self, status: &TaskStatusFile, wake: bool, output: &str) {
        let mut event = self.completion_event_from_output(status, wake, output);
        event.wake = held_wake(&self.held_deliveries, status, wake);
        Bus::global().publish(BusEvent::BackgroundTaskCompleted(event));
    }
}
