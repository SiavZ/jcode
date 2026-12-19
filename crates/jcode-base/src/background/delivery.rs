// Purpose: Submit progress and delivery changes and hold completion wakes for foreground waiters.
// Invariants: Finish serialized changes after caller cancellation and release a suppressed wake at most once.
// Outbound module/file tree:
// crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/handoff.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/bus.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background/responsiveness_tests.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/background/tests/cancellation.rs
// ├── crates/jcode-base/src/background/tests/progress.rs
// └── crates/jcode-base/src/background/transaction_tests.rs
use super::*;

impl BackgroundTaskManager {
    /// Update progress for an existing background task.
    pub async fn update_progress(
        &self,
        task_id: &str,
        progress: BackgroundTaskProgress,
    ) -> Result<Option<TaskStatusFile>> {
        self.update_progress_with_event_kind(task_id, progress, BackgroundTaskEventKind::Progress)
            .await
    }

    /// Record an explicit checkpoint for an existing background task.
    pub async fn update_checkpoint(
        &self,
        task_id: &str,
        progress: BackgroundTaskProgress,
    ) -> Result<Option<TaskStatusFile>> {
        self.update_progress_with_event_kind(task_id, progress, BackgroundTaskEventKind::Checkpoint)
            .await
    }

    async fn update_progress_with_event_kind(
        &self,
        task_id: &str,
        progress: BackgroundTaskProgress,
        event_kind: BackgroundTaskEventKind,
    ) -> Result<Option<TaskStatusFile>> {
        let owner = self.clone();
        let task_id = task_id.to_owned();
        tokio::spawn(async move {
            owner
                .update_progress_with_event_kind_owned(&task_id, progress, event_kind)
                .await
        })
        .await?
    }

    /// Update delivery behavior for an existing background task.
    ///
    /// This supports retroactively enabling notify/wake after the task was already started.
    pub async fn update_delivery(
        &self,
        task_id: &str,
        notify: bool,
        wake: bool,
    ) -> Result<Option<TaskStatusFile>> {
        let owner = self.clone();
        let task_id = task_id.to_owned();
        tokio::spawn(async move { owner.update_delivery_owned(&task_id, notify, wake).await })
            .await?
    }

    /// Hold model delivery of a running task's completion while a foreground
    /// `bg wait` in the task's own session owns its result. False when there
    /// is nothing to hold. The hold lives only in this process's memory.
    pub async fn hold_delivery(&self, task_id: &str, session_id: &str) -> bool {
        let _status_guard = self.progress_updates.lock().await;
        let status_path = self.status_path_for(task_id);
        let Some(status) = self.read_status_file(&status_path).await else {
            return false;
        };
        if status.status != BackgroundTaskStatus::Running
            || !status.wake
            || status.session_id != session_id
        {
            return false;
        }
        let mut held = self
            .held_deliveries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if held.contains_key(task_id) {
            return false;
        }
        held.insert(task_id.to_string(), None);
        true
    }

    /// End a [`Self::hold_delivery`]. A completion that would have woken the
    /// model went out without waking it during the hold; `deliver` publishes
    /// it to the model now, for a waiter that ends without returning it. A
    /// requested stop never woke the model, so it stays passive.
    pub fn held_completion(&self, task_id: &str) -> Option<TaskStatusFile> {
        lock_ignoring_poison(&self.held_deliveries)
            .get(task_id)
            .cloned()
            .flatten()
    }

    pub async fn release_delivery(&self, task_id: &str, deliver: bool) -> Option<TaskStatusFile> {
        let _status_guard = self.progress_updates.lock().await;
        let disk = self.read_status_file(&self.status_path_for(task_id)).await;
        let completion = self.held_completion(task_id);
        let status = match (&completion, disk) {
            (Some(status), _) => status.clone(),
            (None, Some(status)) => status,
            (None, None) => return None,
        };
        let event = if deliver && completion.is_some() {
            Some(self.completion_event(&status, true).await)
        } else {
            None
        };
        lock_ignoring_poison(&self.held_deliveries).remove(task_id);
        if let Some(event) = event {
            Bus::global().publish(BusEvent::BackgroundTaskCompleted(event));
        }
        Some(status)
    }
}
