// Purpose: Send due retries, queued prompts and hidden reminders before running liveness checks.
// Invariants: Honor history and interrupt barriers and restore undelivered queued content in order.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/tick/idle.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/watchdog.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
use super::*;

pub(super) async fn dispatch_idle_work(
    app: &mut App,
    remote: &mut RemoteConnection,
    mut needs_redraw: bool,
) -> bool {
    if let Some(deadline) = app.remote_queue_retry_not_before {
        if Instant::now() < deadline {
            return needs_redraw;
        }
        app.remote_queue_retry_not_before = None;
        // No further server event is guaranteed after a deferred reload.
        // The ordinary tick only handles the visible and hidden queues.
        if !app.is_processing
            && remote.has_loaded_history()
            && (app.pending_prompt_before_history.is_some()
                || app.pending_prompt_after_model_switch.is_some()
                || app.submit_input_on_startup)
        {
            app.pending_queued_dispatch = true;
            return true;
        }
    }

    if dispatch_due_remote_retry(app, remote).await {
        return true;
    }

    // Esc redirect hold. On timeout this arms pending_queued_dispatch, which
    // the next check hands to the normal follow-up path.
    let holding_for_interrupt = app.awaiting_remote_interrupt_ack();
    if holding_for_interrupt || app.pending_queued_dispatch {
        return needs_redraw;
    }

    // After a reload `is_processing` stays false until the History bootstrap
    // reports whether the server is still mid-turn. Dispatching queued work
    // before then would inject follow-ups into the still-running turn.
    if !remote.has_loaded_history() || app.prompt_history_scope.switch_pending {
        return needs_redraw;
    }

    let hold_queue = !app.is_processing && followups::hold_unsupported_video(app, remote);
    if !app.is_processing && !hold_queue && !app.queued_commands.is_empty() {
        // Commands queued with Ctrl+Enter run before queued prompts. Hand them
        // to the follow-up dispatcher, which runs them one at a time.
        app.pending_queued_dispatch = true;
        needs_redraw = true;
    } else if !app.is_processing
        && !hold_queue
        && !app.queued_messages.is_empty()
        && !app.reload_recovery_blocks_queue()
    {
        let mut queued_messages = std::mem::take(&mut app.queued_messages);
        crate::tui::app::commands::drop_stale_incomplete_todo_pokes(app, &mut queued_messages);
        let queued_images = std::mem::take(&mut app.queued_message_images);
        let hidden_reminders = std::mem::take(&mut app.hidden_queued_system_messages);
        let (messages, reminder, display_system_messages) =
            crate::tui::app::helpers::partition_queued_messages(queued_messages, hidden_reminders);
        let combined = messages.join("\n\n");
        crate::tui::app::input::note_typed_batch(app, &messages, &combined);
        let auto_retry = reminder.is_some() && messages.is_empty();
        if !messages.is_empty()
            && !crate::tui::app::commands::queued_messages_are_only_pokes(&messages)
        {
            app.automatic_failover_targets.clear();
            app.automatic_failover_stopped = false;
        }
        crate::logging::info(&format!(
            "Sending queued continuation message ({} chars)",
            combined.len()
        ));
        for msg in display_system_messages {
            app.push_display_message(DisplayMessage::system(msg));
        }
        for msg in &messages {
            // Synthetic continuations are for the model, not user prompts.
            let display = match crate::todo::auto_poke_display_summary(msg) {
                Some(summary) => DisplayMessage::system(summary.to_string()),
                None => DisplayMessage::user(msg.clone()),
            };
            app.push_display_message(display);
        }
        if messages.is_empty() && reminder.is_none() {
            return true;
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
            // The send never reached the server (e.g. the socket died under a
            // reload handoff). Dropping the dequeued messages here would lose
            // them permanently (issue #391); put them back so the queue
            // re-dispatches after reconnect.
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
        } else {
            app.start_queued_turn_timing(&messages);
        }
        needs_redraw = true;
    }

    if !app.is_processing
        && (!app.hidden_queued_system_messages.is_empty()
            || (remote.has_loaded_history() && app.has_pending_cloud_recovery()))
    {
        let reminders = std::mem::take(&mut app.hidden_queued_system_messages);
        app.reload_recovery_dispatch_pending = false;
        let combined = reminders.join("\n\n");
        crate::logging::info(&format!(
            "Sending hidden continuation reminder ({} chars)",
            combined.len()
        ));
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
        needs_redraw = true;
    }

    detect_and_cancel_stall(app, remote).await;
    // The stuck-history watchdog runs earlier in `handle_tick`, before any
    // queue or turn gate can return on missing history.
    needs_redraw |= detect_starved_queued_followup(app);
    needs_redraw |= app.maybe_finish_background_client_reload();
    needs_redraw |= app.maybe_hot_reload_onto_new_binary();
    needs_redraw
}
