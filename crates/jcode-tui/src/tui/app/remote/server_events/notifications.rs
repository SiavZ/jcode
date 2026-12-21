// Purpose: Present runtime activity, background task updates and peer notifications.
// Invariants: Keep file edits stacked, preserve delivery metadata and honor compact notification settings.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/activity_notice.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/mod.rs
use super::*;
use crate::tui::app::remote_notifications::{
    FileActivityEdit, file_activity_stack_message, stack_file_activity_edit,
};

impl App {
    /// Show a peer edit. While the newest transcript row is already a
    /// file-activity row, the edit is folded into it. Returns the row when a
    /// new one was added.
    pub(in crate::tui::app) fn push_file_activity(
        &mut self,
        edit: FileActivityEdit,
    ) -> Option<crate::tui::DisplayMessage> {
        let last = self.display_messages.len().checked_sub(1);
        if let Some((idx, mut stack)) = self.file_activity_stack.take()
            && Some(idx) == last
            && let Some(row) = self.display_messages.get(idx)
            && row.role == "swarm"
            && row
                .title
                .as_deref()
                .is_some_and(|title| title.starts_with("File "))
        {
            let expanded = jcode_tui_messages::parse_collapsible_swarm_content(&row.content)
                .is_some_and(|parsed| parsed.expanded);
            stack_file_activity_edit(&mut stack, edit);
            let message = file_activity_stack_message(&stack, expanded);
            self.replace_display_message_title_and_content(idx, message.title, message.content);
            self.file_activity_stack = Some((idx, stack));
            return None;
        }
        let stack = vec![edit];
        let message = file_activity_stack_message(&stack, false);
        self.push_display_message(message.clone());
        self.file_activity_stack = self
            .display_messages
            .len()
            .checked_sub(1)
            .map(|idx| (idx, stack));
        Some(message)
    }
}

pub(super) fn handle(app: &mut App, event: ServerEvent) -> bool {
    match event {
        ServerEvent::Notification {
            from_session,
            from_name,
            notification_type,
            message,
        } => {
            // The daemon emits one progress notification per dispatched
            // follow-up, not a Done/TurnStarted pair. A skipped poke, worker
            // message or sync-wait notice is not a turn boundary.
            if from_session == "runtime"
                && from_name.as_deref() == Some("daemon continuation")
                && matches!(&notification_type, crate::protocol::NotificationType::Message {
                    scope: Some(scope), ..
                } if scope == "runtime")
            {
                app.note_daemon_poke();
            }
            let sender = from_name
                .clone()
                .or_else(|| crate::id::extract_session_name(&from_session).map(str::to_string))
                .unwrap_or_else(|| from_session[..8.min(from_session.len())].to_string());

            let background_task_scope = matches!(
                &notification_type,
                crate::protocol::NotificationType::Message {
                    scope: Some(scope),
                    ..
                } if scope == "background_task"
            );

            let runtime_activity_scope = match &notification_type {
                crate::protocol::NotificationType::Message {
                    scope: Some(scope), ..
                } if matches!(
                    scope.as_str(),
                    "auth_activity" | "catalog_activity" | "background_activity"
                ) =>
                {
                    Some(scope.as_str())
                }
                _ => None,
            };

            if background_task_scope {
                let presentation = present_swarm_notification(
                    &sender,
                    &notification_type,
                    &message,
                    crate::config::config().display.compact_notifications,
                );
                if crate::message::parse_background_task_progress_notification_markdown(&message)
                    .is_some()
                {
                    app.upsert_running_background_task_progress(&message);
                } else {
                    if let Some(completed) =
                        crate::message::parse_background_task_notification_markdown(&message)
                    {
                        let status = if completed.status.contains("completed") {
                            crate::tui::BackgroundTaskRowStatus::Completed
                        } else {
                            crate::tui::BackgroundTaskRowStatus::Failed
                        };
                        let label = crate::message::background_task_display_label(
                            &completed.tool_name,
                            completed.display_name.as_deref(),
                        );
                        app.finish_background_task(completed.task_id, label, status);
                    }
                }
                app.set_status_notice(presentation.status_notice);
                return false;
            }

            if let Some(scope) = runtime_activity_scope {
                if message.trim().is_empty() {
                    app.set_status_notice(runtime_activity_status_notice(&message));
                    return false;
                }
                if scope == "catalog_activity"
                    && (message.starts_with("**Model ready:**")
                        || message.starts_with("**Model access refreshed**"))
                {
                    app.finish_auth_catalog_refresh();
                }
                if app.onboarding_flow_active()
                    && matches!(scope, "auth_activity" | "catalog_activity")
                {
                    app.set_status_notice(runtime_activity_status_notice(&message));
                    return false;
                }
                if scope == "catalog_activity"
                    && let Some(progress) =
                        crate::message::parse_background_task_progress_notification_markdown(
                            &message,
                        )
                {
                    let status_notice = progress.summary.clone();
                    app.upsert_running_background_task_progress(&message);
                    app.set_status_notice(status_notice);
                    return false;
                } else if scope == "background_activity" {
                    if let Some(completed) =
                        crate::message::parse_background_task_notification_markdown(&message)
                    {
                        let status = if completed.status.contains("completed") {
                            crate::tui::BackgroundTaskRowStatus::Completed
                        } else {
                            crate::tui::BackgroundTaskRowStatus::Failed
                        };
                        let label = crate::message::background_task_display_label(
                            &completed.tool_name,
                            completed.display_name.as_deref(),
                        );
                        app.finish_background_task(completed.task_id, label, status);
                        return false;
                    } else if !app.upsert_running_background_task_started(&message) {
                        app.push_display_message(DisplayMessage::background_task(message.clone()));
                        persist_replay_display_message(app, "background_task", None, &message);
                    }
                } else {
                    app.push_display_message(DisplayMessage::system(message.clone()));
                    persist_replay_display_message(app, "system", None, &message);
                }
                app.set_status_notice(runtime_activity_status_notice(&message));
                return false;
            }

            let presentation = present_swarm_notification(
                &sender,
                &notification_type,
                &message,
                crate::config::config().display.compact_notifications,
            );
            // Plan bookkeeping churn (assignments, version bumps, approvals)
            // arrives constantly while a plan runs. It only needs to pass by
            // on the status line; the inline plan graph message already shows
            // the resulting DAG state in the transcript.
            let plan_scope = matches!(
                &notification_type,
                crate::protocol::NotificationType::Message {
                    scope: Some(scope),
                    ..
                } if scope == "plan"
            );
            if plan_scope {
                app.set_status_notice(format!("{} · {}", presentation.title, presentation.message));
                return false;
            }
            if matches!(
                &notification_type,
                crate::protocol::NotificationType::Message { scope: Some(scope), .. }
                    if scope == "swarm"
            ) && message.starts_with("Agent ")
                && let Some(mut report) =
                    crate::tui::app::remote_notifications::swarm_delivery_display_message(&message)
            {
                if let Some(name) = report
                    .title
                    .as_deref()
                    .and_then(|title| title.strip_prefix("Swarm · "))
                {
                    report.title = Some(format!("Task · {name}"));
                }
                persist_replay_display_message(app, "swarm", report.title.clone(), &report.content);
                app.push_display_message(report);
                app.set_status_notice(presentation.status_notice);
                return true;
            }
            if let Some(edit) =
                crate::tui::app::remote_notifications::FileActivityEdit::from_notification(
                    &sender,
                    &notification_type,
                )
            {
                // Peer edits stack into one row instead of adding one each.
                if let Some(row) = app.push_file_activity(edit) {
                    persist_replay_display_message(app, "swarm", row.title, &row.content);
                }
                app.set_status_notice(presentation.status_notice);
                return false;
            }
            let now = std::time::Instant::now();
            let since_last = app
                .swarm_last_message_at
                .insert(sender.clone(), now)
                .map(|prev| now.duration_since(prev).as_secs_f32());
            let mut swarm_message =
                DisplayMessage::swarm(presentation.title.clone(), presentation.message.clone());
            swarm_message.duration_secs = since_last;
            app.push_display_message(swarm_message);
            persist_replay_display_message(
                app,
                "swarm",
                Some(presentation.title.clone()),
                &presentation.message,
            );
            app.set_status_notice(presentation.status_notice);
            false
        }

        _ => false,
    }
}
