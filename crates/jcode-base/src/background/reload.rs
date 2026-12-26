// Purpose: Drain live work before exec and persist undelivered completions for resumed sessions.
// Invariants: Allow a bounded grace period, preserve settled results and cap the pending queue without overwriting corrupt input.
// Outbound module/file tree:
// crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/reload/tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/claim_tests.rs
// ├── crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/background/reload/tests.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background/tests.rs
// └── crates/jcode-base/src/background/tests/recovery.rs
use super::*;

#[cfg(test)]
#[path = "reload/tests.rs"]
mod tests;

/// How long a reload waits for in-flight in-process background tasks to finish
/// before aborting them.
const RELOAD_TASK_GRACE: Duration = Duration::from_secs(10);

impl BackgroundTaskManager {
    /// Abort every live in-process task before an exec-based server reload.
    ///
    /// `exec` replaces the process image without running destructors, so
    /// without this the spawned task futures simply vanish: their
    /// `kill_on_drop` children (e.g. cargo builds) are never killed and keep
    /// running orphaned, and their status files stay `Running` until the next
    /// process's reconcile sweep happens to notice. Aborting the handles here
    /// drops the futures (killing children) and persisting a terminal
    /// `Failed` status makes the interruption deterministic and immediately
    /// visible to `bg wait`/`bg status` and self-dev queue reconciliation.
    ///
    /// Returns the number of tasks finalized.
    pub async fn abort_live_tasks_for_reload(&self) -> usize {
        self.abort_live_tasks_for_reload_with_grace(RELOAD_TASK_GRACE)
            .await
    }

    /// Like [`Self::abort_live_tasks_for_reload`], but first gives live
    /// in-process tasks up to `grace` to finish on their own. A reload is
    /// server-wide, so without this one session's reload killed other
    /// sessions' short in-flight work (codemode calls, swarm sends, quick
    /// auto-backgrounded tools) mid side effect. Self-dev build/test tasks
    /// are not waited for: the reload is usually triggered by one of them.
    pub async fn abort_live_tasks_for_reload_with_grace(&self, grace: Duration) -> usize {
        let mut waited = self.drain_live_tasks_for_reload(grace).await;
        let tasks: Vec<RunningTask> = {
            let mut map = self.tasks.write().await;
            map.drain().map(|(_, task)| task).collect()
        };
        // One that ended after the last look is in neither list yet.
        waited.retain(|ended| tasks.iter().all(|task| task.task_id != ended.task_id));
        self.record_ended_tasks(&mut waited).await;
        let mut finalized = 0;
        let mut pending_completions = Vec::new();

        for task in tasks {
            task.handle.abort();
            // Wait (bounded) for the aborted future to actually drop, so
            // kill_on_drop children are killed before the upcoming exec.
            match tokio::time::timeout(Duration::from_secs(2), task.handle).await {
                Ok(Ok(Ok(_))) => {}
                Ok(Ok(Err(error))) => crate::logging::warn(&format!(
                    "Background task returned an error during reload: {error:#}"
                )),
                Ok(Err(error)) if error.is_cancelled() => {}
                Ok(Err(error)) => {
                    crate::logging::warn(&format!("Background task failed during reload: {error}"))
                }
                Err(error) => crate::logging::warn(&format!(
                    "Background task did not stop before reload: {error}"
                )),
            }

            // Serialize with the task's independent completion job: either its
            // terminal status is already saved, or it will see ours and stop.
            let _status_guard = self.progress_updates.lock().await;
            let (notify_flag, wake_flag) = *task.delivery_flags.borrow();
            let prior_status = self.read_status_file(&task.status_path).await;
            let was_running = prior_status
                .as_ref()
                .is_none_or(|status| status.status == BackgroundTaskStatus::Running);
            let error = "Interrupted by server reload: the owning server process was replaced before the task finished".to_string();
            let final_status = match prior_status {
                // The task finished first: keep its real terminal status. The
                // drain above took its live-map claim, so it was not delivered.
                Some(status) if !was_running => status,
                prior_status => {
                    let mut final_status = TaskStatusFile {
                        task_id: task.task_id,
                        tool_name: task.tool_name,
                        display_name: prior_status
                            .as_ref()
                            .and_then(|status| status.display_name.clone())
                            .or(task.display_name),
                        session_id: task.session_id,
                        status: BackgroundTaskStatus::Failed,
                        exit_code: None,
                        error: Some(error.clone()),
                        started_at: task.started_at_rfc3339,
                        completed_at: Some(chrono::Utc::now().to_rfc3339()),
                        duration_secs: Some(task.started_at.elapsed().as_secs_f64()),
                        pid: None,
                        owner_pid: Some(std::process::id()),
                        owner_instance: Some(model::process_instance_token().to_string()),
                        detached: false,
                        notify: notify_flag,
                        wake: wake_flag,
                        progress: prior_status
                            .as_ref()
                            .and_then(|status| status.progress.clone()),
                        event_history: match prior_status {
                            Some(status) => status.event_history,
                            None => Vec::new(),
                        },
                        stall_wake_seconds: None,
                    };
                    push_task_event(
                        &mut final_status,
                        terminal_event_record(BackgroundTaskStatus::Failed, None, Some(&error)),
                    );
                    self.write_status_file(&task.status_path, &final_status)
                        .await;
                    finalized += 1;
                    final_status
                }
            };
            if notify_flag || wake_flag {
                let output_file = self.output_path_for(&final_status.task_id);
                let output_preview = if was_running {
                    error.clone()
                } else {
                    match fs::read_to_string(&output_file).await {
                        Ok(output) if output.len() > 500 => {
                            format!("{}...", crate::util::truncate_str(&output, 500))
                        }
                        Ok(output) => output,
                        Err(read_error) => final_status.error.clone().unwrap_or_else(|| {
                            format!("Cannot read reload completion output: {read_error}")
                        }),
                    }
                };
                pending_completions.push(BackgroundTaskCompleted {
                    task_id: final_status.task_id.clone(),
                    tool_name: final_status.tool_name.clone(),
                    display_name: final_status.display_name.clone(),
                    session_id: final_status.session_id.clone(),
                    status: final_status.status.clone(),
                    exit_code: final_status.exit_code,
                    output_preview,
                    output_file,
                    duration_secs: final_status.duration_secs.unwrap_or(0.0),
                    notify: notify_flag,
                    wake: wake_flag,
                });
            }
        }

        if !pending_completions.is_empty() {
            let _status_guard = self.progress_updates.lock().await;
            self.append_pending_completions(pending_completions).await;
        }

        finalized
    }

    /// Save completions for delivery when their session next resumes. The
    /// caller holds `progress_updates`, which also serializes the drain.
    pub(super) async fn append_pending_completions(
        &self,
        completions: Vec<BackgroundTaskCompleted>,
    ) -> bool {
        let pending_path = self.pending_completions_path();
        let persist = async {
            let mut existing = read_pending_completions(&pending_path).await?;
            existing.extend(completions);
            // Sessions that never resume (or other daemons sharing this dir)
            // never drain theirs: keep only the newest entries.
            let excess = existing.len().saturating_sub(PENDING_COMPLETIONS_CAP);
            existing.drain(..excess);
            write_pending_completions(pending_path.clone(), existing).await
        }
        .await;
        if let Err(error) = persist {
            crate::logging::warn(&format!("Cannot persist reload completions: {error:#}"));
            return false;
        }
        true
    }

    pub(super) fn pending_completions_path(&self) -> PathBuf {
        self.output_dir.join("reload-pending-completions.json")
    }

    /// Wait (bounded) for live non-selfdev tasks to finish naturally. Each one
    /// that asked for notify/wake goes to the record as soon as it ended, so it
    /// is redelivered after the reload instead of being lost with the shut-down
    /// sessions. Returns those that have not ended.
    async fn drain_live_tasks_for_reload(&self, grace: Duration) -> Vec<WaitedTask> {
        if grace.is_zero() {
            return Vec::new();
        }
        let mut waited: Vec<WaitedTask> = {
            // A task leaves this map and publishes its end under one lock, so
            // whoever delivers one of these ends finds it in `reload_wakes`.
            let live = self.tasks.read().await;
            let mut wakes = lock_ignoring_poison(&self.reload_wakes);
            live.values()
                .filter(|task| !task.tool_name.starts_with("selfdev"))
                .map(|task| {
                    let (notify, wake) = *task.delivery_flags.borrow();
                    let recorded = ReloadWake {
                        recorded: wake,
                        left: false,
                    };
                    wakes.insert(task.task_id.clone(), recorded);
                    WaitedTask {
                        task_id: task.task_id.clone(),
                        status_path: task.status_path.clone(),
                        notify,
                        wake,
                    }
                })
                .collect()
        };
        let deadline = tokio::time::Instant::now() + grace;
        loop {
            self.record_ended_tasks(&mut waited).await;
            if waited.is_empty() || tokio::time::Instant::now() >= deadline {
                return waited;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Move those of `waited` that have left the live map to the record.
    async fn record_ended_tasks(&self, waited: &mut Vec<WaitedTask>) {
        let ended: Vec<WaitedTask> = {
            let live = self.tasks.read().await;
            waited
                .extract_if(.., |task| !live.contains_key(&task.task_id))
                .collect()
        };
        let _status_guard = self.progress_updates.lock().await;
        let mut completions = Vec::new();
        for task in ended.iter().filter(|task| task.notify || task.wake) {
            let Some(mut status) = self.read_status_file(&task.status_path).await else {
                continue;
            };
            if status.status == BackgroundTaskStatus::Running {
                continue;
            }
            status.notify = task.notify;
            let wake = lock_ignoring_poison(&self.reload_wakes)
                .get(&task.task_id)
                .is_some_and(|wake| wake.recorded);
            completions.push(self.completion_event(&status, wake).await);
        }
        if completions.is_empty() || self.append_pending_completions(completions.clone()).await {
            return;
        }
        // The next daemon will not know of them, so this one wakes for them. It
        // gets those back that it had left to the record.
        for completion in completions {
            let wake = lock_ignoring_poison(&self.reload_wakes).remove(&completion.task_id);
            if wake.is_some_and(|wake| wake.left) {
                Bus::global().publish(BusEvent::BackgroundTaskCompleted(completion));
            }
        }
    }

    /// Leave the wake for this task to the next daemon, if a running reload
    /// records it. When the record cannot take the task, it is published again.
    pub fn leave_wake_to_reload(&self, task_id: &str) -> bool {
        let mut wakes = lock_ignoring_poison(&self.reload_wakes);
        let Some(wake) = wakes.get_mut(task_id) else {
            return false;
        };
        wake.left |= wake.recorded;
        wake.recorded
    }

    /// Whoever opens the session next still hears of its recorded tasks, but
    /// those that `ends` names start no turn. False when the record still asks
    /// for one of them because it could not be changed.
    pub async fn end_reload_wakes(&self, session_id: &str, ends: impl Fn(&str) -> bool) -> bool {
        let _status_guard = self.progress_updates.lock().await;
        let path = self.pending_completions_path();
        let changed = async {
            let mut entries = match read_pending_completions(&path).await {
                Ok(entries) => entries,
                Err(error) => {
                    // The next daemon cannot read it either, so it wakes nobody.
                    crate::logging::warn(&format!("Cannot load reload completions: {error:#}"));
                    return Ok(());
                }
            };
            let mut changed = false;
            for entry in &mut entries {
                if entry.session_id == session_id && ends(&entry.task_id) {
                    changed |= std::mem::replace(&mut entry.wake, false);
                }
            }
            if changed {
                write_pending_completions(path.clone(), entries).await?;
            }
            anyhow::Ok(())
        }
        .await;
        if let Err(error) = &changed {
            crate::logging::warn(&format!("Cannot end the wakes of {session_id}: {error:#}"));
        }
        changed.is_ok()
    }

    /// Say whether the next daemon wakes for this task, if a reload records it.
    /// Take the wake before something else delivers it, and give it back when
    /// that failed. False when the record holds it and could not be changed.
    pub async fn set_wake_after_reload(&self, task_id: &str, wake: bool) -> bool {
        let _status_guard = self.progress_updates.lock().await;
        let path = self.pending_completions_path();
        let changed = async {
            let mut entries = match read_pending_completions(&path).await {
                Ok(entries) => entries,
                Err(error) => {
                    // The next daemon cannot read it either, so it wakes nobody.
                    crate::logging::warn(&format!("Cannot load reload completions: {error:#}"));
                    return Ok(());
                }
            };
            let differs = |entry: &&mut BackgroundTaskCompleted| {
                entry.task_id == task_id && entry.wake != wake
            };
            let Some(entry) = entries.iter_mut().find(differs) else {
                return Ok(());
            };
            entry.wake = wake;
            write_pending_completions(path.clone(), entries).await
        }
        .await;
        if let Err(error) = changed {
            crate::logging::warn(&format!("Cannot change a reload completion: {error:#}"));
            return false;
        }
        if let Some(known) = lock_ignoring_poison(&self.reload_wakes).get_mut(task_id) {
            known.recorded = wake;
        }
        true
    }
}

/// The wake for a task that a reload waits for.
pub(super) struct ReloadWake {
    /// The record asks the next daemon for it.
    recorded: bool,
    /// This daemon did not start it, because the record asks for it.
    left: bool,
}

/// A task a reload waits for, with the delivery it asked for.
struct WaitedTask {
    task_id: String,
    status_path: PathBuf,
    notify: bool,
    wake: bool,
}

const PENDING_COMPLETIONS_CAP: usize = 256;

/// Off the async workers: the file can hold `PENDING_COMPLETIONS_CAP` entries.
pub(super) async fn write_pending_completions(
    path: PathBuf,
    entries: Vec<BackgroundTaskCompleted>,
) -> Result<()> {
    tokio::task::spawn_blocking(move || crate::storage::write_json(&path, &entries)).await?
}

pub(super) async fn read_pending_completions(
    path: &std::path::Path,
) -> Result<Vec<BackgroundTaskCompleted>> {
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}
