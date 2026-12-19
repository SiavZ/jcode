// Purpose: Apply confirmed soft interrupts, memory injections and activity snapshots.
// Invariants: Flush pending assistant output before delivery and distinguish typed file notices from ordinary user input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/turn_system_reminder.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── crates/jcode-tui/src/tui/stream_buffer.rs
use super::*;

pub(super) fn handle(app: &mut App, event: ServerEvent) -> bool {
    match event {
        ServerEvent::SoftInterruptInjected {
            content,
            display_role,
            point,
            tools_skipped,
            ..
        } => {
            crate::logging::info(&format!(
                "REMOTE_INTERRUPT_EVENT_RECEIVED kind=soft_interrupt_injected session={:?} point={} display_role={:?} tools_skipped={:?} content_bytes={} content_chars={} pending_soft_interrupts={}",
                app.remote_session_id,
                point,
                display_role,
                tools_skipped,
                content.len(),
                content.chars().count(),
                app.pending_soft_interrupts.len()
            ));
            let ops = app.stream_buffer.flush();
            app.apply_stream_ops(ops);
            if !app.streaming.streaming_text.is_empty() {
                let duration = app.display_turn_duration_secs();
                let flushed = app.take_streaming_text();
                let flushed = app.collapse_reasoning_for_commit(flushed);
                if !flushed.trim().is_empty() {
                    app.push_display_message(DisplayMessage {
                        role: "assistant".to_string(),
                        content: flushed,
                        tool_calls: vec![],
                        duration_secs: duration,
                        title: None,
                        tool_data: None,
                    });
                }
                app.push_turn_footer(duration);
            }
            let injected_images = app.mark_soft_interrupt_injected(&content);
            let role = display_role.unwrap_or_else(|| "user".to_string());
            if role == "background_task" {
                if let Some(completed) =
                    crate::message::parse_background_task_notification_markdown(&content)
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
                // Task chrome does not replace a chronological delivery entry.
                app.push_display_message(DisplayMessage::background_task(content.clone()));
            } else if role == "file_activity"
                || (role == "system" && content.starts_with("⚠ File activity: "))
            {
                // The stacked file-activity row already shows these edits.
                // Add a row only when this client never received them.
                if app.file_activity_stack.is_none() {
                    let row =
                        crate::tui::app::remote_notifications::typed_file_activity_display_message(
                            &content,
                        )
                        .unwrap_or_else(|| DisplayMessage::system(content.clone()));
                    app.push_display_message(row);
                }
            } else if let Some(swarm) =
                crate::tui::app::remote_notifications::swarm_delivery_display_message(&content)
            {
                // Worker reports are shown on receipt, even if the coordinator is busy.
                let already_shown = swarm
                    .title
                    .as_deref()
                    .and_then(|title| title.strip_prefix("Swarm · "))
                    .is_some_and(|name| {
                        let receipt = format!("Task · {name}");
                        app.display_messages().iter().rev().take(32).any(|message| {
                            if message.role != "swarm"
                                || message.title.as_deref() != Some(receipt.as_str())
                            {
                                return false;
                            }
                            jcode_tui_messages::parse_collapsible_swarm_content(&message.content)
                                .and_then(|parsed| content.trim().strip_prefix(parsed.body.trim()))
                                .is_some_and(|tail| tail.is_empty() || tail.starts_with("\n\n"))
                        })
                    });
                if !already_shown {
                    app.push_display_message(swarm);
                }
            } else if let Some(reminder) =
                crate::tui::app::turn::system_reminder::system_reminder_body(&content)
            {
                // A reminder that follows a swarm delivery only tells the model
                // how to reply to the row above it. Other reminders get their
                // own row, without the model-facing tags.
                let annotates_swarm_row = app
                    .display_messages()
                    .last()
                    .is_some_and(|message| message.role == "swarm");
                if !annotates_swarm_row && !reminder.is_empty() {
                    // The late MCP announcement lists every tool with its
                    // schema for the model. Show only a one-line summary.
                    let shown =
                        crate::tui::app::turn::system_reminder::late_mcp_announcement_summary(
                            reminder,
                        )
                        .unwrap_or_else(|| reminder.to_string());
                    app.push_display_message(
                        DisplayMessage::system(shown).with_title("Context notification"),
                    );
                }
            } else if role == jcode_tui_messages::jarvis::JARVIS_USER_ROLE {
                app.push_display_message(DisplayMessage::jarvis_user(content.clone()));
                if !injected_images.is_empty() {
                    app.publish_user_image_previews(&injected_images);
                }
            } else {
                // Do not coalesce repeated system injections: each delivery is
                // its own event in the conversation timeline.
                let is_user = role == "user";
                let title = (role == "system").then(|| "Context notification".to_string());
                let shown = if role == "system" {
                    crate::todo::auto_poke_display_summary(&content)
                        .map(str::to_string)
                        .unwrap_or_else(|| content.clone())
                } else {
                    content.clone()
                };
                app.push_display_message(DisplayMessage {
                    role,
                    content: shown,
                    tool_calls: vec![],
                    duration_secs: None,
                    title,
                    tool_data: None,
                });
                if is_user && !injected_images.is_empty() {
                    app.publish_user_image_previews(&injected_images);
                }
            }
            if let Some(n) = tools_skipped {
                app.set_status_notice(format!("⚡ {} tool(s) skipped", n));
            }
            false
        }
        ServerEvent::MemoryInjected {
            count,
            prompt,
            display_prompt,
            prompt_chars: _,
            computed_age_ms,
        } => {
            // The server confirms actual context injection. A stale local
            // toggle must not hide what the model received.
            let plural = if count == 1 { "memory" } else { "memories" };
            let display_prompt = if let Some(display_prompt) = display_prompt {
                display_prompt.clone()
            } else if prompt.trim().is_empty() {
                "# Memory\n\n## Notes\n1. (content unavailable from server event)".to_string()
            } else {
                prompt.clone()
            };
            crate::memory::record_injected_prompt(&prompt, count, computed_age_ms);
            let summary = if count == 1 {
                "🧠 auto-recalled 1 memory".to_string()
            } else {
                format!("🧠 auto-recalled {} memories", count)
            };
            app.push_display_message(DisplayMessage::memory(summary, display_prompt));
            app.set_status_notice(format!("🧠 {} relevant {} injected", count, plural));
            false
        }
        ServerEvent::MemoryActivity { activity } => {
            if app.memory_enabled {
                crate::memory::apply_remote_activity_snapshot(&activity);
            }
            false
        }

        _ => false,
    }
}
