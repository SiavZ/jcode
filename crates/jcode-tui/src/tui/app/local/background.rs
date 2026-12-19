// Purpose: Apply completion, stall and progress reports from local background tasks.
// Invariants: Deduplicate waking completions separately from passive reports and throttle repeated progress notices.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// └── crates/jcode-tui/src/tui/app/local/events.rs
use super::*;

const BACKGROUND_PROGRESS_NOTICE_MIN_INTERVAL: Duration = Duration::from_millis(400);
const BACKGROUND_PROGRESS_IDENTICAL_NOTICE_TTL: Duration = Duration::from_secs(2);
pub(super) fn handle_background_task_completed(app: &mut App, task: BackgroundTaskCompleted) {
    if task.session_id == app.session.id {
        let label = crate::message::background_task_display_label(
            &task.tool_name,
            task.display_name.as_deref(),
        );
        let status = if task.status == crate::bus::BackgroundTaskStatus::Completed {
            crate::tui::BackgroundTaskRowStatus::Completed
        } else {
            crate::tui::BackgroundTaskRowStatus::Failed
        };
        app.finish_background_task(task.task_id.clone(), label, status);
    }
    if !task.notify || task.session_id != app.session.id {
        return;
    }

    let notification = format_background_task_notification_markdown(&task);
    app.set_status_notice(background_task_status_notice(&task));

    if app.is_processing {
        // Mid-turn, the transcript cannot take a user message between a tool
        // call and its result. Deliver it once the turn ends, like a queued
        // soft interrupt; process_queued_messages starts that follow-up turn.
        if task.wake && first_model_delivery(&task) {
            app.push_display_message(DisplayMessage::background_task(notification.clone()));
            app.hidden_queued_system_messages.push(notification);
        }
    } else if !task.wake {
        // As in server mode, a completion that must not wake the model (such
        // as a requested stop) is only shown, never written to its history.
        if first_model_delivery(&task) {
            app.push_display_message(DisplayMessage::background_task(notification));
        }
    } else if first_model_delivery(&task) {
        app.push_display_message(DisplayMessage::background_task(notification.clone()));
        app.add_provider_message(Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: notification,
                cache_control: None,
            }]
            .into(),
            timestamp: Some(chrono::Utc::now()),
            tool_duration_ms: None,
        });
        app.session.add_message_with_display_role(
            Role::User,
            vec![ContentBlock::Text {
                text: format_background_task_notification_markdown(&task),
                cache_control: None,
            }],
            Some(StoredDisplayRole::BackgroundTask),
        );
        let _ = app.session.save();

        if !app.cloud_handoff_blocks_work() {
            app.pending_turn = true;
            app.is_processing = true;
            app.status = ProcessingStatus::Sending;
            if app.processing_started.is_none() {
                app.processing_started = Some(std::time::Instant::now());
            }
            app.visible_turn_started = Some(std::time::Instant::now());
        }
    }
}

/// A turn's tool-execution loop subscribes to the bus beside the main loop, so
/// one completion can arrive twice; only the first reaches the model. Keyed by
/// `wake` too: a passive copy is only shown, so it must not stop a later
/// waking republish (an interrupted `bg wait` releasing its hold) from
/// reaching the model.
/// shortcut: process-wide and never pruned (one small key per finished task);
/// move onto `App` if sessions ever run thousands of background tasks.
fn first_model_delivery(task: &BackgroundTaskCompleted) -> bool {
    static DELIVERED: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashSet<(String, String, bool)>>,
    > = std::sync::LazyLock::new(Default::default);
    DELIVERED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert((task.session_id.clone(), task.task_id.clone(), task.wake))
}

pub(super) fn handle_background_task_stalled(
    app: &mut App,
    task: crate::bus::BackgroundTaskStalled,
) {
    if task.session_id != app.session.id {
        return;
    }

    let notification = crate::message::format_background_task_stalled_markdown(&task);
    let percent = app
        .background_task_rows_ref()
        .iter()
        .find(|row| row.task_id == task.task_id)
        .and_then(|row| row.percent);
    app.upsert_running_background_task(
        task.task_id.clone(),
        crate::message::background_task_display_label(
            &task.tool_name,
            task.display_name.as_deref(),
        ),
        percent,
    );
    let label = crate::message::background_task_display_label(
        &task.tool_name,
        task.display_name.as_deref(),
    );
    app.set_status_notice(if task.elapsed_review {
        format!(
            "Background task review · {label} · running {:.0}s",
            task.running_secs
        )
    } else {
        format!(
            "Background task stalled · {label} · no output for {}s",
            task.stall_wake_seconds
        )
    });

    if !app.is_processing {
        app.push_display_message(DisplayMessage::background_task(notification.clone()));
        app.add_provider_message(Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: notification.clone(),
                cache_control: None,
            }]
            .into(),
            timestamp: Some(chrono::Utc::now()),
            tool_duration_ms: None,
        });
        app.session.add_message_with_display_role(
            Role::User,
            vec![ContentBlock::Text {
                text: notification,
                cache_control: None,
            }],
            Some(StoredDisplayRole::BackgroundTask),
        );
        let _ = app.session.save();

        if task.wake && !app.cloud_handoff_blocks_work() {
            app.pending_turn = true;
            app.is_processing = true;
            app.status = ProcessingStatus::Sending;
            if app.processing_started.is_none() {
                app.processing_started = Some(std::time::Instant::now());
            }
            app.visible_turn_started = Some(std::time::Instant::now());
        }
    }
}

pub(super) fn handle_background_task_progress(app: &mut App, event: BackgroundTaskProgressEvent) {
    if event.session_id != app.session.id {
        return;
    }

    let label = crate::message::background_task_display_label(
        &event.tool_name,
        event.display_name.as_deref(),
    );
    app.upsert_running_background_task(event.task_id.clone(), label, event.progress.percent);

    let notice = format!(
        "Background task · {} · {}",
        crate::message::background_task_display_label(
            &event.tool_name,
            event.display_name.as_deref()
        ),
        crate::background::format_progress_summary(&event.progress)
    );
    maybe_set_background_progress_notice(app, notice);
}

fn maybe_set_background_progress_notice(app: &mut App, notice: String) {
    let now = Instant::now();
    if let Some((current, at)) = app.status_notice.as_ref() {
        let age = now.saturating_duration_since(*at);
        if current == &notice && age < BACKGROUND_PROGRESS_IDENTICAL_NOTICE_TTL {
            return;
        }
        if current.starts_with("Background task ·") && age < BACKGROUND_PROGRESS_NOTICE_MIN_INTERVAL
        {
            return;
        }
    }

    app.set_status_notice(notice);
}
