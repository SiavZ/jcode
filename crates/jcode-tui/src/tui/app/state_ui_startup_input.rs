// Purpose: Persist startup submissions and reconstruct drafts, queues and view settings from reload data.
// Invariants: Keep marker ownership and retry delays with the correct session and handle missing legacy fields.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-base/src/client_input.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage.rs
// └── external: serde_json [runtime]
use super::*;

impl App {
    pub(crate) fn save_startup_message_for_session(session_id: &str, message: String) {
        if message.trim().is_empty() {
            return;
        }
        if let Ok(jcode_dir) = crate::storage::jcode_dir() {
            let path = jcode_dir.join(format!("client-input-{}", session_id));
            let inferred_hints = infer_spawned_session_startup_hints(&message);
            let data = serde_json::json!({
                "cursor": 0,
                "input": "",
                "pending_images": [],
                "submit_on_restore": false,
                "queued_messages": [],
                "hidden_queued_system_messages": [message],
                "startup_status_notice": inferred_hints.as_ref().map(|(status, _)| status.clone()),
                "startup_display_message_title": inferred_hints.as_ref().map(|(_, (title, _))| title.clone()),
                "startup_display_message": inferred_hints.as_ref().map(|(_, (_, body))| body.clone()),
                "interleave_message": serde_json::Value::Null,
                "pending_soft_interrupts": [],
                "pending_soft_interrupt_resend": [],
                "rate_limit_pending_message": serde_json::Value::Null,
                "rate_limit_reset_in_ms": serde_json::Value::Null,
                "observe_mode_enabled": false,
                "observe_page_markdown": "",
                "observe_page_updated_at_ms": 0,
                "split_view_enabled": false,
                "todos_view_enabled": false,
            });
            if let Err(error) = std::fs::write(&path, data.to_string()) {
                crate::logging::warn(&format!("Could not save reload input: {error}"));
            }
        }
    }

    pub(crate) fn save_startup_submission_for_session(
        session_id: &str,
        input: String,
        pending_images: Vec<(String, String)>,
    ) {
        crate::client_input::save_startup_submission_for_session(session_id, input, pending_images);
    }

    pub(in crate::tui::app) fn restore_input_for_reload(
        session_id: &str,
    ) -> Option<RestoredReloadInput> {
        let jcode_dir = crate::storage::jcode_dir().ok()?;
        let path = jcode_dir.join(format!("client-input-{}", session_id));
        if !path.exists() {
            return None;
        }
        let data = std::fs::read_to_string(&path).ok()?;
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::warn(&format!("Could not remove restored input file: {error}"));
        }

        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&data) {
            let input = value
                .get("input")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let cursor = value.get("cursor").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let pending_images = value
                .get("pending_images")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            Some((
                                item.get("media_type")?.as_str()?.to_string(),
                                item.get("data")?.as_str()?.to_string(),
                            ))
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let submit_on_restore = value
                .get("submit_on_restore")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let queued_messages = value
                .get("queued_messages")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let queued_message_images = value
                .get("queued_message_images")
                .or_else(|| value.get("queued_images"))
                .and_then(|images| {
                    serde_json::from_value::<Vec<(String, String)>>(images.clone()).ok()
                })
                .unwrap_or_default();
            let interleave_images = value
                .get("interleave_images")
                .and_then(|images| {
                    serde_json::from_value::<Vec<(String, String)>>(images.clone()).ok()
                })
                .unwrap_or_default();
            let mut queued_commands = Vec::new();
            let mut queued_command_attachments = Vec::new();
            if let Some(commands) = value.get("queued_commands").and_then(|v| v.as_array()) {
                let payloads = match value.get("queued_command_attachments") {
                    None => None,
                    Some(serde_json::Value::Array(slots)) => Some(slots),
                    Some(_) => {
                        crate::logging::warn("Invalid queued command attachment list");
                        None
                    }
                };
                // Pair by original slot so a malformed command cannot shift
                // its attachments onto the next valid command.
                for (index, command) in commands.iter().enumerate() {
                    let Some(text) = command.as_str() else {
                        continue;
                    };
                    let attachments = match payloads.and_then(|items| items.get(index)) {
                        None => Vec::new(), // Legacy snapshots have no attachment slots.
                        Some(items) => {
                            serde::Deserialize::deserialize(items).unwrap_or_else(|error| {
                                crate::logging::warn(&format!(
                                    "Cannot restore attachments for queued command {index}: {error}"
                                ));
                                Vec::new()
                            })
                        }
                    };
                    queued_commands.push(text.to_owned());
                    queued_command_attachments.push(attachments);
                }
            }
            let hidden_queued_system_messages = value
                .get("hidden_queued_system_messages")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let startup_status_notice = value
                .get("startup_status_notice")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty());
            let startup_display_message = value
                .get("startup_display_message")
                .and_then(|v| v.as_str())
                .map(|body| {
                    let title = value
                        .get("startup_display_message_title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Launch")
                        .to_string();
                    (title, body.to_string())
                })
                .filter(|(_, body)| !body.is_empty());
            let interleave_message = value
                .get("interleave_message")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty() || !interleave_images.is_empty());
            let pending_soft_interrupts = value
                .get("pending_soft_interrupts")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let pending_soft_interrupt_resend =
                value.get("pending_soft_interrupt_resend").map(|v| {
                    v.as_array()
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|item| item.as_str().map(|s| s.to_string()))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                });
            let pending_soft_interrupt_resend_images = value
                .get("pending_soft_interrupt_resend_images")
                .and_then(|images| {
                    serde_json::from_value::<Vec<(String, String)>>(images.clone()).ok()
                })
                .unwrap_or_default();
            let rate_limit_pending_message = value
                .get("rate_limit_pending_message")
                .and_then(|pending| pending.as_object())
                .map(|pending| super::super::PendingRemoteMessage {
                    jarvis_voice: pending
                        .get("jarvis_voice")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    content: pending
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    images: pending
                        .get("images")
                        .and_then(|v| v.as_array())
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|item| {
                                    let pair = item.as_array()?;
                                    let first = pair.first()?.as_str()?;
                                    let second = pair.get(1)?.as_str()?;
                                    Some((first.to_string(), second.to_string()))
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default(),
                    is_system: pending
                        .get("is_system")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    system_reminder: pending
                        .get("system_reminder")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    auto_retry: pending
                        .get("auto_retry")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    retry_attempts: pending
                        .get("retry_attempts")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u8,
                    retry_at: None,
                    // Older reload files have no count: start at 0 for those.
                    overload_attempts: pending
                        .get("overload_attempts")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u8,
                });
            let rate_limit_reset = value
                .get("rate_limit_reset_in_ms")
                .and_then(|v| v.as_u64())
                .map(|delay_ms| Instant::now() + Duration::from_millis(delay_ms));
            let mut rate_limit_pending_message = rate_limit_pending_message;
            if let (Some(pending), Some(reset)) =
                (&mut rate_limit_pending_message, rate_limit_reset)
            {
                pending.retry_at = Some(reset);
            }
            let observe_mode_enabled = value
                .get("observe_mode_enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let observe_page_markdown = value
                .get("observe_page_markdown")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let observe_page_updated_at_ms = value
                .get("observe_page_updated_at_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let split_view_enabled = value
                .get("split_view_enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let todos_view_enabled = value
                .get("todos_view_enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let todo_confidence_spike_challenged = value
                .get("todo_confidence_spike_challenged")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let cursor = cursor.min(input.len());
            return Some(RestoredReloadInput {
                last_submitted_draft: Self::decode_retained_draft(&value),
                input,
                cursor,
                pending_images,
                pasted_contents: Self::decode_reload_pastes(&value),
                image_markers: super::super::input_images::InputImageMarkers::from_saved(&value),
                submit_on_restore,
                queued_messages,
                queued_message_images,
                queued_commands,
                queued_command_attachments,
                hidden_queued_system_messages,
                startup_status_notice,
                startup_display_message,
                interleave_message,
                interleave_images,
                pending_soft_interrupts,
                pending_soft_interrupt_resend,
                pending_soft_interrupt_resend_images,
                rate_limit_pending_message,
                rate_limit_reset,
                observe_mode_enabled,
                observe_page_markdown,
                observe_page_updated_at_ms,
                split_view_enabled,
                todos_view_enabled,
                todo_confidence_spike_challenged,
                final_response_todo_fingerprint: value
                    .get("final_response_todo_fingerprint")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                last_auto_poke_fingerprint: value
                    .get("last_auto_poke_fingerprint")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                auto_poke_attempts: value
                    .get("auto_poke_attempts")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    .min(u8::MAX as u64) as u8,
                peer_poke_fingerprint: value
                    .get("peer_poke_fingerprint")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                last_todo_ownership_fingerprint: value
                    .get("last_todo_ownership_fingerprint")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            });
        }

        let (cursor_str, input) = data.split_once('\n')?;
        let cursor = cursor_str.parse::<usize>().unwrap_or(0);
        let cursor = cursor.min(input.len());
        Some(RestoredReloadInput {
            input: input.to_string(),
            cursor,
            ..Default::default()
        })
    }
}
