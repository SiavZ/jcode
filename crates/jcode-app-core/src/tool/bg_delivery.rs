//! Purpose: Retain foreground wait delivery ownership through preview reads and abandoned replies.
use super::*;
/// A `bg wait` delivery hold. Dropped without [`Self::release`] (the wait was
/// abandoned), it hands a completion that arrived meanwhile back to the model.
pub(super) struct DeliveryHold(pub(super) Option<String>);

impl DeliveryHold {
    pub(super) fn completion(&self) -> Option<background::TaskStatusFile> {
        background::global().held_completion(self.0.as_deref()?)
    }
    pub(super) async fn release(mut self) -> Option<background::TaskStatusFile> {
        let status = background::global()
            .release_delivery(self.0.as_deref()?, false)
            .await;
        self.0 = None;
        status
    }
}

impl Drop for DeliveryHold {
    fn drop(&mut self) {
        if let Some(task_id) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                background::global().release_delivery(&task_id, true).await;
            });
        }
    }
}

pub(super) fn finish_wait_result(
    mut wait_result: Option<background::BackgroundTaskWaitResult>,
    completion: Option<background::TaskStatusFile>,
) -> Option<background::BackgroundTaskWaitResult> {
    if let Some(completion) = completion
        && is_terminal(&completion.status)
        && wait_result
            .as_ref()
            .is_none_or(|result| !is_terminal(&result.task.status))
    {
        // It finished after the wait returned (or the wait lost
        // it): its completion went out without waking the model,
        // so this reply delivers it.
        let result = wait_result.get_or_insert(background::BackgroundTaskWaitResult {
            reason: background::BackgroundTaskWaitReason::Finished,
            task: completion.clone(),
            progress_event: None,
            event_record: None,
        });
        result.reason = background::BackgroundTaskWaitReason::Finished;
        result.task = completion;
    }
    wait_result
}

pub(super) fn is_terminal(status: &BackgroundTaskStatus) -> bool {
    !matches!(status, BackgroundTaskStatus::Running)
}

pub(super) fn is_success(status: &BackgroundTaskStatus, exit_code: Option<i32>) -> Option<bool> {
    match status {
        BackgroundTaskStatus::Running => None,
        BackgroundTaskStatus::Completed => Some(exit_code.unwrap_or(0) == 0),
        BackgroundTaskStatus::Superseded => Some(true),
        BackgroundTaskStatus::Failed => Some(false),
    }
}
