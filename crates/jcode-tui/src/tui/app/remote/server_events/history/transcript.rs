// Purpose: Recover verified delta prefixes, deduplicate transcripts and finish reload recovery.
// Invariants: Require the advertised prefix before applying a delta and clear stale rewind output before it can reappear.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history_fingerprint.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── crates/jcode-tui/src/tui/stream_buffer.rs
use super::*;

fn prepend_history_prefix(
    messages: &mut Vec<crate::protocol::HistoryMessage>,
    prefix: Vec<DisplayMessage>,
) {
    messages.splice(
        ..0,
        prefix
            .into_iter()
            .map(|msg| crate::protocol::HistoryMessage {
                response_stats: None,
                role: if msg.is_jarvis_user() {
                    jcode_tui_messages::jarvis::JARVIS_USER_ROLE.into()
                } else {
                    msg.role
                },
                content: msg.content,
                tool_calls: (!msg.tool_calls.is_empty()).then_some(msg.tool_calls),
                tool_data: msg.tool_data,
            }),
    );
}

pub(super) fn restore_prefix(
    app: &mut App,
    remote: &mut impl RemoteEventState,
    session_id: &str,
    messages: &mut Vec<crate::protocol::HistoryMessage>,
    images: &mut Vec<crate::session::RenderedImage>,
    messages_base_count: Option<usize>,
    images_unchanged: bool,
) -> Option<bool> {
    if let Some(base_count) = messages_base_count {
        // Delta History: the server verified our advertised prefix and
        // sent only the messages after it. Rebuild the full list so the
        // rest of this handler (fingerprints, replace) is unchanged.
        let Some((prefix, prefix_images)) = app.take_history_base_prefix(session_id, base_count)
        else {
            if remote.has_loaded_history() && app.remote_session_id.as_deref() == Some(session_id) {
                // A full History (e.g. a watchdog re-request) already
                // won the race; this late delta carries nothing new.
                return Some(false);
            }
            crate::logging::warn(&format!(
                "Delta History for {} (base={}) without a matching local prefix; requesting full history",
                session_id, base_count
            ));
            app.idle_hibernation.history_reload_needed = true;
            return Some(true);
        };
        if images_unchanged {
            match prefix_images {
                Some(local) => *images = local,
                None => {
                    app.idle_hibernation.history_reload_needed = true;
                    return Some(true);
                }
            }
        }
        prepend_history_prefix(messages, prefix);
        crate::logging::info(&format!(
            "Applied delta History for {}: base={}, total={}",
            session_id,
            base_count,
            messages.len()
        ));
    } else {
        app.advertised_history_base = None;
    }

    None
}
pub(super) fn restore(
    app: &mut App,
    session_id: &str,
    messages: Vec<crate::protocol::HistoryMessage>,
    session_changed: bool,
    checkpoint_history: bool,
) {
    if !crate::tui::is_ssh_remote()
        && messages.is_empty()
        && !session_changed
        && !app.display_messages().is_empty()
        && !app.checkpoint_conversation_restore_pending(session_id)
    {
        crate::logging::info(
            "Preserving locally restored display history for metadata-only History bootstrap",
        );
    } else {
        let fingerprint = history_payload_fingerprint(&messages);
        let last_applied = last_applied_history_fingerprint(&app.remote_client_instance_id);
        if !crate::tui::is_ssh_remote()
            && !app.conversation_rewind_history_pending(session_id)
            && should_skip_identical_history_payload(
                session_changed,
                app.display_messages().is_empty(),
                last_applied.as_ref(),
                session_id,
                fingerprint,
            )
        {
            // Watchdog re-requests and reconnect re-bootstraps can
            // redeliver a byte-identical full payload seconds apart.
            // Rebuilding the transcript would stack multi-megabyte
            // transient arenas for zero visible change, so drop the
            // payload here instead of re-applying it.
            crate::logging::info(&format!(
                "Skipping re-apply of identical History payload (session={}, messages={}, fingerprint={:x})",
                session_id,
                messages.len(),
                fingerprint
            ));
            drop(messages);
        } else {
            let mut restored_messages: Vec<DisplayMessage> = messages
                .into_iter()
                .map(|msg| DisplayMessage {
                    role: msg.role,
                    content: msg.content,
                    tool_calls: msg.tool_calls.unwrap_or_default(),
                    duration_secs: None,
                    title: None,
                    tool_data: msg.tool_data,
                })
                .collect();
            crate::tui::app::remote_notifications::normalize_swarm_delivery_messages(
                &mut restored_messages,
            );
            app.replace_display_messages(restored_messages);
            // A same-session forced re-apply (rewind / rewind-undo
            // truncation, or a deferred bootstrap) rebuilds the
            // transcript without running the session_changed
            // clears above. Drop any streaming preview diagram so
            // it cannot keep rendering a mermaid block from a
            // message that was just truncated away. This is safe
            // for a genuinely live stream: every streaming render
            // frame re-registers the preview
            // (markdown_render_full.rs set_streaming_preview_diagram).
            if !session_changed {
                crate::tui::mermaid::clear_streaming_preview_diagram();
                // A rewind (or rewind-undo) re-apply can race a
                // stale `Done` from the just-finished turn: the
                // History payload is written directly to the
                // socket by handle_get_history while the Done is
                // still queued in the per-client event forwarder
                // (server/client_lifecycle.rs), so the client can
                // apply the truncated transcript FIRST and process
                // the Done SECOND. The Done handler flushes
                // stream_buffer and commits any non-empty
                // streaming_text as an assistant message plus a
                // turn footer, resurrecting content that was just
                // rewound away. Drop all stale streaming state
                // here so the late Done settles the turn without
                // appending anything. This is gated on the pending
                // rewind notice (armed by the client /rewind path
                // before the redelivery) because other same-session
                // re-applies, like a reconnect bootstrap during a
                // live turn, may hold legitimately buffered stream
                // chunks. The server rejects rewinds while a turn
                // is processing, so streaming state present at this
                // point is stale by construction.
                if app.pending_remote_rewind_notice.is_some()
                    || app.checkpoint_conversation_restore_pending(session_id)
                    || crate::tui::is_ssh_remote()
                {
                    app.stream_buffer.clear();
                    app.clear_streaming_render_state();
                    app.streaming_tool_calls.clear();
                    app.batch_progress = None;
                    app.thought_line_inserted = false;
                    app.thinking_prefix_emitted = false;
                    app.thinking_buffer.clear();
                    app.streaming.streaming_input_tokens = 0;
                    app.streaming.streaming_output_tokens = 0;
                    app.streaming.streaming_cache_read_tokens = None;
                    app.streaming.streaming_cache_creation_tokens = None;
                    app.reset_streaming_tps();
                }
            }
            record_applied_history_fingerprint(
                &app.remote_client_instance_id,
                session_id,
                fingerprint,
            );
        }
    }

    if history_matches_pending_startup_prompt(app) {
        crate::logging::info(
            "Reload-restored startup prompt already present in server history; skipping client resubmit",
        );
        app.submit_input_on_startup = false;
        app.input.clear();
        app.cursor_pos = 0;
        app.pending_images.clear();
        app.set_status_notice("Reload complete - prompt preserved");
    }
    restore_pending_startup_prompt_echo(app);
    app.note_runtime_memory_event_force("history_loaded", "remote_history_applied");
    crate::process_memory::release_retained_heap("client_history_loaded");
    if checkpoint_history {
        app.rewind_ui.restore_history_received = true;
        app.rewind_ui.replaced_session = None;
        app.idle_hibernation.history_reload_needed = false;
    }
    app.finish_legacy_rewind_notice();
}
pub(super) fn finish_reload(
    app: &mut App,
    session_id: &str,
    was_interrupted: Option<bool>,
    reload_recovery: Option<crate::protocol::ReloadRecoverySnapshot>,
) {
    let should_consume_pending_reload_status = match app.pending_reload_reconnect_status.as_ref() {
        Some(PendingReloadReconnectStatus::AwaitingHistory {
            session_id: Some(expected),
        }) => expected == session_id,
        Some(PendingReloadReconnectStatus::AwaitingHistory { session_id: None }) => true,
        _ => false,
    };
    let pending_reload_reconnect_status = if should_consume_pending_reload_status {
        app.pending_reload_reconnect_status.take()
    } else {
        None
    };

    let reload_recovery = match reload_recovery {
        // Another client or the daemon already runs or ran it.
        Some(directive) if directive.accepted => None,
        directive => directive.or_else(|| {
            ReloadContext::recovery_directive(None, was_interrupted == Some(true), "", None)
        }),
    };
    if let Some(reload_recovery) = reload_recovery
        && !app.display_messages.is_empty()
    {
        crate::logging::info(&format!(
            "History payload requested reload recovery continuation: session={} was_interrupted={:?}",
            session_id, was_interrupted
        ));
        if let Some(notice) = reload_recovery.reconnect_notice.as_ref()
            && !app.reload_info.iter().any(|existing| existing == notice)
        {
            app.reload_info.push(notice.clone());
        }
        if !queue_reload_continuation_once(
            app,
            session_id,
            reload_recovery,
            "Reload complete - continuing because a recovery directive was pending.",
        ) {
            crate::logging::info(&format!(
                "History payload reload recovery continuation already scheduled: session={}",
                session_id
            ));
        }
    } else if pending_reload_reconnect_status.is_some() {
        let message = match was_interrupted {
            Some(false) => {
                "Reload complete - no continuation needed because the previous response had already finished."
            }
            Some(true) => {
                "Reload complete - no continuation queued because no recovery directive was available for the interrupted turn."
            }
            None => {
                "Reload complete - no continuation needed because the server did not report an interrupted turn."
            }
        };
        crate::logging::info(&format!(
            "History payload completed reload reconnect without continuation: session={} was_interrupted={:?}",
            session_id, was_interrupted
        ));
        app.push_display_message(DisplayMessage::system(message.to_string()));
    }
}
