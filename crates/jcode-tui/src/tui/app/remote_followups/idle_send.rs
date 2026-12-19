// Purpose: Send the next idle follow-up: an interleaved message, then queued messages, then hidden continuation reminders.
// Invariants: Interleaved sends keep their staged images; a failed queued or reminder send goes back to the front of its queue.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_followups/idle_send.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
//! Idle follow-up sends: interleaved messages, queued messages and hidden reminders.

use super::*;

/// Send the next idle follow-up, in priority order: a staged interleave
/// message, then the queued user messages, then hidden continuation reminders.
pub(super) async fn dispatch_idle_followup(app: &mut App, remote: &mut RemoteConnection) {
    if let Some(interleave_msg) = app.interleave_message.take() {
        // Carry the staged attachments through. A local revert of #627 had this
        // passing `vec![]`, which silently dropped every image on an interleaved
        // send while still compiling, so the comment marks why the take matters.
        let interleave_images = std::mem::take(&mut app.interleave_images);
        if !interleave_msg.trim().is_empty() || !interleave_images.is_empty() {
            app.automatic_failover_targets.clear();
            app.automatic_failover_stopped = false;
            app.push_display_message(DisplayMessage {
                role: "user".to_string(),
                content: interleave_msg.clone(),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
            if let Err(e) = begin_remote_send(
                app,
                remote,
                interleave_msg,
                interleave_images,
                false,
                None,
                false,
                0,
            )
            .await
            {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to send message: {}",
                    e
                )));
            }
        }
    } else if !app.queued_messages.is_empty() && !app.reload_recovery_blocks_queue() {
        let mut queued_messages = std::mem::take(&mut app.queued_messages);
        crate::tui::app::commands::drop_stale_incomplete_todo_pokes(app, &mut queued_messages);
        let queued_images = std::mem::take(&mut app.queued_message_images);
        let hidden_reminders = std::mem::take(&mut app.hidden_queued_system_messages);
        let (messages, reminder, display_system_messages) =
            crate::tui::app::helpers::partition_queued_messages(queued_messages, hidden_reminders);
        if messages.is_empty() && reminder.is_none() {
            return;
        }
        let combined = messages.join("\n\n");
        let preserve_visible_turn =
            crate::tui::app::commands::queued_messages_are_only_pokes(&messages);
        if !messages.is_empty() && !preserve_visible_turn {
            app.automatic_failover_targets.clear();
            app.automatic_failover_stopped = false;
        }
        let auto_retry = reminder.is_some() && messages.is_empty();
        for msg in display_system_messages {
            app.push_display_message(DisplayMessage::system(msg));
        }
        for msg in &messages {
            if !crate::tui::app::commands::is_poke_message(msg) {
                app.push_display_message(DisplayMessage::user(msg.clone()));
            }
        }
        if !combined.is_empty() {
            if preserve_visible_turn {
                app.visible_turn_started.get_or_insert_with(Instant::now);
            } else {
                app.visible_turn_started = Some(Instant::now());
            }
        }
        if begin_remote_send(
            app,
            remote,
            combined.clone(),
            queued_images.clone(),
            true,
            reminder.clone(),
            auto_retry,
            0,
        )
        .await
        .is_err()
        {
            // Do not drop a dequeued follow-up whose send never reached the
            // server (issue #391); restore it for redispatch after reconnect.
            crate::logging::error(
                "Failed to send queued continuation message; restoring it to the queue",
            );
            if let Some(reminder) = reminder {
                app.hidden_queued_system_messages.insert(0, reminder);
            }
            if !combined.is_empty() || !queued_images.is_empty() {
                app.queued_messages.insert(0, combined);
                app.queued_message_images.splice(0..0, queued_images);
            }
        }
    } else if !app.hidden_queued_system_messages.is_empty() || app.has_pending_cloud_recovery() {
        let reminders = std::mem::take(&mut app.hidden_queued_system_messages);
        app.reload_recovery_dispatch_pending = false;
        let combined = reminders.join("\n\n");
        if begin_remote_send(
            app,
            remote,
            String::new(),
            vec![],
            true,
            Some(combined.clone()),
            true,
            0,
        )
        .await
        .is_err()
        {
            crate::logging::error(
                "Failed to send hidden continuation reminder; restoring it to the queue",
            );
            if !combined.is_empty() {
                app.hidden_queued_system_messages.insert(0, combined);
            }
        }
    }
}
