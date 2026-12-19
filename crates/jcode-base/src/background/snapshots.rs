// Purpose: Summarize live progress and index persisted detached work by session for synchronous readers.
// Invariants: Avoid waiting on async locks, bound directory rescans and verify process liveness before returning matches.
// Outbound module/file tree:
// crates/jcode-base/src/background/snapshots.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/platform.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/snapshots.rs
// ├── crates/jcode-base/src/background.rs
// └── crates/jcode-base/src/background/tests.rs
use super::*;

impl BackgroundTaskManager {
    /// Best-effort synchronous snapshot of currently running tasks.
    /// This avoids async calls in render paths.
    pub fn running_snapshot(&self) -> (usize, Vec<String>, Option<RunningBackgroundProgress>) {
        let Ok(tasks) = self.tasks.try_read() else {
            return (0, Vec::new(), None);
        };

        let mut rows: Vec<RunningBackgroundProgress> = Vec::new();
        for task in tasks.values() {
            let status = std::fs::read_to_string(&task.status_path)
                .ok()
                .and_then(|content| serde_json::from_str::<TaskStatusFile>(&content).ok());
            let progress = status.as_ref().and_then(|status| status.progress.clone());
            let label = status
                .as_ref()
                .and_then(|status| status.display_name.clone())
                .or_else(|| task.display_name.clone())
                .unwrap_or_else(|| task.tool_name.clone());

            rows.push(RunningBackgroundProgress {
                task_id: task.task_id.clone(),
                tool_name: task.tool_name.clone(),
                label,
                detail: progress.map(|progress| format_progress_display(&progress, 10)),
            });
        }

        rows.sort_by(|a, b| b.task_id.cmp(&a.task_id));
        let latest = rows.iter().find(|row| row.detail.is_some()).cloned();

        (
            tasks.len(),
            rows.iter().map(|row| row.label.clone()).collect(),
            latest,
        )
    }

    /// Best-effort synchronous lookup of detached tasks that are still running
    /// for a specific session.
    ///
    /// This is primarily used during self-dev reload recovery, where the new
    /// process needs to remind the agent that a previous `bash` command was
    /// persisted into the background instead of being interrupted.
    pub fn persisted_detached_running_tasks_for_session(
        &self,
        session_id: &str,
    ) -> Vec<TaskStatusFile> {
        // The task directory accumulates thousands of status files and every
        // History bootstrap asks this question, so a reconnect storm re-read,
        // re-parsed, and re-stat'ed all of them per client. Keep one index of
        // running detached tasks, rebuilt only when the directory changes
        // (its mtime moves when a status file is created, renamed, or removed;
        // status files are replaced atomically) or after a short TTL.
        struct Index {
            dir_mtime: Option<std::time::SystemTime>,
            built_at: Instant,
            running: Vec<TaskStatusFile>,
        }
        static INDEX: std::sync::LazyLock<std::sync::Mutex<Option<Index>>> =
            std::sync::LazyLock::new(Default::default);
        // New tasks create a status file (moving the dir mtime), and tasks that
        // finished are dropped below by the pid liveness filter, so the TTL
        // only bounds exotic in-place edits. Keep it long enough that the index
        // prewarmed at server start covers a whole reconnect storm.
        const TTL: std::time::Duration = std::time::Duration::from_secs(30);

        let dir_mtime = std::fs::metadata(&self.output_dir)
            .and_then(|meta| meta.modified())
            .ok();
        let mut guard = INDEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let fresh = guard.as_ref().is_some_and(|index| {
            index.dir_mtime.is_some()
                && index.dir_mtime == dir_mtime
                && index.built_at.elapsed() < TTL
        });
        if !fresh {
            let mut running = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&self.output_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                        continue;
                    }
                    let Some(status) = std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|content| serde_json::from_str::<TaskStatusFile>(&content).ok())
                    else {
                        continue;
                    };
                    if status.status == BackgroundTaskStatus::Running && status.detached {
                        running.push(status);
                    }
                }
            }
            *guard = Some(Index {
                dir_mtime,
                built_at: Instant::now(),
                running,
            });
        }
        let mut matches: Vec<TaskStatusFile> = guard
            .as_ref()
            .map(|index| {
                index
                    .running
                    .iter()
                    .filter(|status| status.session_id == session_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        drop(guard);
        matches.retain(|status| status.pid.is_some_and(crate::platform::is_process_running));

        matches.sort_by(|a, b| a.task_id.cmp(&b.task_id));
        matches
    }
}
