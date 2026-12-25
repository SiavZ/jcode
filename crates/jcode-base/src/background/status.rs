// Purpose: Reconcile persisted tasks on startup and reads, drain resumed completions and await progress or settlement.
// Invariants: Skip known terminal files during sweeps, bound waits and keep each reload completion until its receiver has stored it.
// Outbound module/file tree:
// crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/claim_tests.rs
// ├── crates/jcode-base/src/background/cleanup.rs
// ├── crates/jcode-base/src/background/handoff_exit_tests.rs
// ├── crates/jcode-base/src/background/live_output_tests.rs
// ├── crates/jcode-base/src/background/reload/tests.rs
// ├── crates/jcode-base/src/background/responsiveness_tests.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/background/tests/cancellation.rs
// ├── crates/jcode-base/src/background/tests/progress.rs
// ├── crates/jcode-base/src/background/tests/recovery.rs
// └── crates/jcode-base/src/background/transaction_tests.rs
use super::reload::{read_pending_completions, write_pending_completions};
use super::*;

impl BackgroundTaskManager {
    pub(super) async fn finalize_detached_status_if_needed(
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
        let owner = self.clone();
        let path = status_path.to_path_buf();
        let fallback = status.clone();
        match tokio::spawn(async move {
            owner
                .finalize_detached_status_if_needed_owned(status, &path)
                .await
        })
        .await
        {
            Ok(status) => status,
            Err(error) => {
                crate::logging::warn(&format!("Background reconciliation failed: {error}"));
                fallback
            }
        }
    }

    /// Finalize an orphaned non-detached `Running` status file as `Failed`.
    ///
    /// The owning process's task future died with the process (crash or
    /// exec-based server reload), so without this the file reads `Running`
    /// forever: `bg list`/`bg status` show a phantom task and `bg wait`
    /// blocks until its timeout.
    async fn finalize_orphaned_status_if_needed(
        &self,
        status: TaskStatusFile,
        status_path: &std::path::Path,
    ) -> TaskStatusFile {
        if !Self::status_is_reconcilable_orphan(&status) {
            return status;
        }
        let owner = self.clone();
        let path = status_path.to_path_buf();
        let fallback = status.clone();
        match tokio::spawn(async move {
            owner
                .finalize_orphaned_status_if_needed_owned(status, &path)
                .await
        })
        .await
        {
            Ok(status) => status,
            Err(error) => {
                crate::logging::warn(&format!("Background reconciliation failed: {error}"));
                fallback
            }
        }
    }

    /// [`Self::reconcile_orphaned_tasks`], run at most once in this process.
    pub async fn reconcile_orphaned_tasks_once(&self) -> usize {
        *self
            .startup_sweep
            .get_or_init(|| self.reconcile_orphaned_tasks())
            .await
    }

    /// Startup/reload sweep: mark orphaned non-detached `Running` status
    /// files as `Failed` with a "server reloaded" note.
    ///
    /// Only owner-tagged files are considered, using the liveness rules of
    /// [`Self::status_is_reconcilable_orphan`]. Files without owner metadata
    /// (written by older builds, or by processes that legitimately still run
    /// them) are left untouched: the task dir is shared machine-wide, so
    /// without owner metadata there is no safe way to distinguish a phantom
    /// from another live process's task. Returns how many files were
    /// reconciled.
    pub async fn reconcile_orphaned_tasks(&self) -> usize {
        let mut reconciled = 0;
        let Ok(mut entries) = fs::read_dir(&self.output_dir).await else {
            return reconciled;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(status) = self.read_status_file(&path).await else {
                continue;
            };
            if !Self::status_is_reconcilable_orphan(&status) {
                continue;
            }
            if self.tasks.read().await.contains_key(&status.task_id) {
                continue;
            }
            self.finalize_orphaned_status_if_needed(status, &path).await;
            reconciled += 1;
        }
        reconciled
    }

    /// Periodic maintenance pass: reconcile tasks that may still be running
    /// and return the number of status files on disk.
    ///
    /// `list` opens, parses and reconciles every status file through tokio's
    /// blocking pool, which costs several thread wakeups per file, and the
    /// task directory keeps thousands of finished tasks. A once-a-minute
    /// caller (the runtime memory heartbeat) made that the server's largest
    /// source of idle wakeups. This lists the directory in one blocking call
    /// and only reads files not yet seen in a terminal state, so a quiet
    /// server reads nothing after the first pass.
    ///
    /// Reconciliation is kept because it is what finalizes a detached task,
    /// and publishes its completion, when the task outlived the server that
    /// started it and no one is waiting on it. The count is by file
    /// extension, so an unparseable status file is included.
    pub async fn sweep(&self) -> usize {
        let dir = self.output_dir.clone();
        let paths = tokio::task::spawn_blocking(move || {
            std::fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.extension().is_some_and(|e| e == "json"))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default();

        let pending: Vec<PathBuf> = {
            let mut settled = self.settled.lock().await;
            // Drop entries for files that were cleaned up.
            if settled.len() > paths.len() {
                let present: std::collections::HashSet<&PathBuf> = paths.iter().collect();
                settled.retain(|path| present.contains(path));
            }
            paths
                .iter()
                .filter(|path| !settled.contains(*path))
                .cloned()
                .collect()
        };

        for path in pending {
            let Some(status) = self.read_status_file(&path).await else {
                continue;
            };
            let status = self.finalize_detached_status_if_needed(status, &path).await;
            let status = self.finalize_orphaned_status_if_needed(status, &path).await;
            if status.status != BackgroundTaskStatus::Running {
                self.settled.lock().await.insert(path);
            }
        }

        paths.len()
    }

    /// Runtime-owned futures cannot cross a serverless generation boundary.
    pub async fn has_live_session_tasks(&self, session_id: &str) -> bool {
        self.tasks
            .read()
            .await
            .values()
            .any(|task| task.session_id == session_id)
    }

    /// List all tasks (both running and completed from disk)
    pub async fn list(&self) -> Vec<TaskStatusFile> {
        let mut results = Vec::new();

        // Read all status files from disk
        if let Ok(mut entries) = fs::read_dir(&self.output_dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();
                if path.extension().map(|e| e == "json").unwrap_or(false)
                    && let Some(status) = self.read_status_file(&path).await
                {
                    let reconciled = self.finalize_detached_status_if_needed(status, &path).await;
                    let reconciled = self
                        .finalize_orphaned_status_if_needed(reconciled, &path)
                        .await;
                    results.push(reconciled);
                }
            }
        }

        // Sort by task_id (which includes timestamp)
        results.sort_by(|a, b| b.task_id.cmp(&a.task_id));
        results
    }

    /// Get status of a specific task
    pub async fn status(&self, task_id: &str) -> Option<TaskStatusFile> {
        let status_path = self.status_path_for(task_id);
        let status = self.read_status_file(&status_path).await?;
        let status = self
            .finalize_detached_status_if_needed(status, &status_path)
            .await;
        Some(
            self.finalize_orphaned_status_if_needed(status, &status_path)
                .await,
        )
    }

    /// Live tasks publish after persisting completion or progress. Use disk
    /// as a slower safety net for these, but retain the one-second fallback
    /// for detached work and tasks owned by another process.
    pub fn wait_recheck_interval(&self, tasks: &[TaskStatusFile]) -> Duration {
        let local = tasks.iter().all(|task| {
            task.status != BackgroundTaskStatus::Running
                || (!task.detached && self.is_live_task(&task.task_id))
        });
        Duration::from_secs(if local { 5 } else { 1 })
    }

    /// Get full output of a task
    pub async fn output(&self, task_id: &str) -> Option<String> {
        let output_path = self.output_path_for(task_id);
        fs::read_to_string(&output_path).await.ok()
    }

    /// Wait for a task to finish, emit progress, or reach the caller's maximum wait.
    ///
    /// This combines bus-driven wakeups with a light periodic status reconciliation so
    /// detached tasks, missed broadcast messages, or crash/reload edges still return no
    /// later than `max_wait` and can notice completion without active polling by the agent.
    pub async fn wait(
        &self,
        task_id: &str,
        max_wait: Duration,
        return_on_progress: bool,
    ) -> Option<BackgroundTaskWaitResult> {
        let mut bus_rx = Bus::global().subscribe();
        let initial = self.status(task_id).await?;
        if initial.status != BackgroundTaskStatus::Running {
            return Some(BackgroundTaskWaitResult {
                reason: BackgroundTaskWaitReason::AlreadyFinished,
                task: initial,
                progress_event: None,
                event_record: None,
            });
        }
        if max_wait.is_zero() {
            return Some(BackgroundTaskWaitResult {
                reason: BackgroundTaskWaitReason::Timeout,
                task: initial,
                progress_event: None,
                event_record: None,
            });
        }

        let mut last_progress = initial.progress.clone();
        let deadline = TokioInstant::now() + max_wait;
        let timeout = tokio::time::sleep_until(deadline);
        tokio::pin!(timeout);
        let interval = self.wait_recheck_interval(std::slice::from_ref(&initial));
        let mut poll = tokio::time::interval_at(TokioInstant::now() + interval, interval);
        poll.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = &mut timeout => {
                    let task = self.status(task_id).await?;
                    let reason = if task.status == BackgroundTaskStatus::Running {
                        BackgroundTaskWaitReason::Timeout
                    } else {
                        BackgroundTaskWaitReason::Finished
                    };
                    return Some(BackgroundTaskWaitResult {
                        reason,
                        task,
                        progress_event: None,
                        event_record: None,
                    });
                }
                _ = poll.tick() => {
                    let task = self.status(task_id).await?;
                    if task.status != BackgroundTaskStatus::Running {
                        return Some(BackgroundTaskWaitResult {
                            reason: BackgroundTaskWaitReason::Finished,
                            task,
                            progress_event: None,
                            event_record: None,
                        });
                    }
                    if return_on_progress && task.progress != last_progress {
                        let event_record = task.event_history.last().cloned();
                        return Some(BackgroundTaskWaitResult {
                            reason: progress_wait_reason(event_record.as_ref()),
                            progress_event: None,
                            task,
                            event_record,
                        });
                    }
                    last_progress = task.progress.clone();
                }
                event = bus_rx.recv() => {
                    match event {
                        Ok(BusEvent::BackgroundTaskCompleted(event)) if ownership::matches(&initial.session_id, task_id, &event.session_id, &event.task_id) => {
                            let task = self.status(task_id).await?;
                            return Some(BackgroundTaskWaitResult {
                                reason: BackgroundTaskWaitReason::Finished,
                                task,
                                progress_event: None,
                                event_record: None,
                            });
                        }
                        Ok(BusEvent::BackgroundTaskProgress(event)) if ownership::matches(&initial.session_id, task_id, &event.session_id, &event.task_id) => {
                            if return_on_progress {
                                let task = self.status(task_id).await?;
                                let event_record = task.event_history.last().cloned();
                                return Some(BackgroundTaskWaitResult {
                                    reason: progress_wait_reason(event_record.as_ref()),
                                    task,
                                    progress_event: Some(event),
                                    event_record,
                                });
                            }
                        }
                        Ok(BusEvent::BackgroundTaskStalled(event)) if ownership::matches(&initial.session_id, task_id, &event.session_id, &event.task_id) => {
                            // A stall is always worth returning: the caller
                            // should decide whether to keep waiting or act.
                            let task = self.status(task_id).await?;
                            return Some(BackgroundTaskWaitResult {
                                reason: BackgroundTaskWaitReason::Stalled,
                                task,
                                progress_event: None,
                                event_record: None,
                            });
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let task = self.status(task_id).await?;
                            if task.status != BackgroundTaskStatus::Running {
                                return Some(BackgroundTaskWaitResult {
                                    reason: BackgroundTaskWaitReason::Finished,
                                    task,
                                    progress_event: None,
                                    event_record: None,
                                });
                            }
                            if return_on_progress && task.progress != last_progress {
                                let event_record = task.event_history.last().cloned();
                                return Some(BackgroundTaskWaitResult {
                                    reason: progress_wait_reason(event_record.as_ref()),
                                    progress_event: None,
                                    task,
                                    event_record,
                                });
                            }
                            last_progress = task.progress.clone();
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            let task = self.status(task_id).await?;
                            let reason = if task.status == BackgroundTaskStatus::Running {
                                BackgroundTaskWaitReason::Timeout
                            } else {
                                BackgroundTaskWaitReason::Finished
                            };
                            return Some(BackgroundTaskWaitResult {
                                reason,
                                task,
                                progress_event: None,
                                event_record: None,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// Hand over the completions that a reload interrupted, or that this
    /// process's startup sweep found orphaned, for `session_id`. One leaves the
    /// record only once `accept` took it. `claim`: nothing can tell a repeated
    /// wake from the first, so the record stops asking for it before `accept`
    /// sends it. If that cannot be saved, nothing is handed over.
    pub async fn hand_over_reload_completions(
        &self,
        session_id: &str,
        claim: bool,
        accept: impl Fn(&BackgroundTaskCompleted) -> futures::future::BoxFuture<'static, bool>,
    ) -> Vec<BackgroundTaskCompleted> {
        self.reconcile_orphaned_tasks_once().await;
        let _status_guard = self.progress_updates.lock().await;
        let pending_path = self.pending_completions_path();
        let entries = match read_pending_completions(&pending_path).await {
            Ok(entries) => entries,
            Err(error) => {
                // Preserve unreadable/corrupt data for diagnosis rather than deleting it.
                crate::logging::warn(&format!("Cannot load reload completions: {error:#}"));
                return Vec::new();
            }
        };
        let wakes = |entry: &BackgroundTaskCompleted| entry.session_id == session_id && entry.wake;
        let claim = claim && entries.iter().any(wakes);
        if claim {
            let mut claimed = entries.clone();
            for entry in claimed.iter_mut().filter(|entry| wakes(entry)) {
                entry.wake = false;
            }
            if let Err(error) = write_pending_completions(pending_path.clone(), claimed).await {
                crate::logging::warn(&format!("Cannot claim reload completions: {error:#}"));
                return Vec::new();
            }
        }
        let (mut matched, mut remaining) = (Vec::new(), Vec::new());
        for entry in entries {
            if entry.session_id == session_id && accept(&entry).await {
                matched.push(entry);
            } else {
                remaining.push(entry);
            }
        }
        if matched.is_empty() && !claim {
            return matched;
        }
        let update = if remaining.is_empty() {
            tokio::fs::remove_file(&pending_path)
                .await
                .map_err(anyhow::Error::from)
        } else {
            write_pending_completions(pending_path.clone(), remaining).await
        };
        if let Err(error) = update {
            // They were taken all the same. The next hand-over repeats no wake:
            // it is claimed, or its delivery id is known.
            crate::logging::warn(&format!("Cannot drain reload completions: {error:#}"));
        }
        matched
    }

    #[cfg(test)]
    pub async fn take_reload_pending_completions(
        &self,
        session_id: &str,
    ) -> Vec<BackgroundTaskCompleted> {
        self.hand_over_reload_completions(session_id, false, |_| Box::pin(async { true }))
            .await
    }
}
