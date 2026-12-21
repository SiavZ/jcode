// Purpose: Settle interruptions, guardrail refusals, completed turns and request rejections.
// Invariants: Do not settle a local turn for a server-owned resume and requeue rejected continuations without duplication.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// └── crates/jcode-tui/src/tui/stream_buffer.rs
use super::*;

pub(super) fn handle(
    app: &mut App,
    event: ServerEvent,
    remote: &mut impl RemoteEventState,
    had_remote_resume_activity: bool,
    usage_recovery: Option<crate::protocol::UsageRecoveryCursor>,
) -> bool {
    match event {
        ServerEvent::Interrupted => {
            session_persistence::flush_pending_improve_mode(app);
            app.finish_failed_remote_call();
            crate::logging::info(&format!(
                "REMOTE_INTERRUPT_EVENT_RECEIVED kind=interrupted session={:?} current_message_id={:?} is_processing={} status={:?} streaming_text_bytes={} pending_soft_interrupts={} queued_messages={}",
                app.remote_session_id,
                app.current_message_id,
                app.is_processing,
                app.status,
                app.streaming.streaming_text.len(),
                app.pending_soft_interrupts.len(),
                app.queued_messages.len()
            ));
            let keep_pending_retry = app
                .rate_limit_pending_message
                .as_ref()
                .is_some_and(|pending| pending.auto_retry && app.rate_limit_reset.is_some());
            if !keep_pending_retry {
                app.restore_retained_remote_draft();
                app.clear_pending_remote_retry();
            }
            let recovered_local = recover_local_interleave_to_queue(app, "interrupt");
            let ops = app.stream_buffer.flush();
            app.apply_stream_ops(ops);
            if !app.streaming.streaming_text.is_empty() {
                let content = app.take_streaming_text();
                let content = app.collapse_reasoning_for_commit(content);
                if !content.trim().is_empty() {
                    app.push_display_message(DisplayMessage {
                        role: "assistant".to_string(),
                        content,
                        tool_calls: Vec::new(),
                        duration_secs: app.display_turn_duration_secs(),
                        title: None,
                        tool_data: None,
                    });
                }
            }
            app.clear_streaming_render_state();
            app.stream_buffer.clear();
            app.streaming_tool_calls.clear();
            app.batch_progress = None;
            app.thought_line_inserted = false;
            app.thinking_prefix_emitted = false;
            app.thinking_buffer.clear();
            if recovered_local || !app.pending_soft_interrupts.is_empty() {
                crate::logging::info(&format!(
                    "Preserving {} pending soft interrupt(s) across interrupt",
                    app.pending_soft_interrupts.len()
                ));
            }
            app.schedule_queued_dispatch_after_interrupt();
            // Esc redirect: the follow-up may live only in pending soft
            // interrupts (not counted by has_queued_followups). Arm dispatch
            // so recovery sends it as the next turn right away.
            if app.remote_interrupt_ack_deadline.take().is_some() && app.has_pending_user_followup()
            {
                app.pending_queued_dispatch = true;
            }
            app.push_display_message(DisplayMessage::system("Interrupted"));
            app.is_processing = false;
            app.status = ProcessingStatus::Idle;
            app.stream_message_ended = false;
            app.processing_started = None;
            app.hold_current_remote_request();
            app.finish_local_resume_if_idle();
            remote.clear_pending();
            remote.reset_call_output_tokens_seen();
            let auto_poked = app.schedule_turn_end_followups();
            if !auto_poked {
                app.clear_visible_turn_started();
            }
            auto_poked
        }
        ServerEvent::ProviderGuardrail {
            stop_reason,
            message,
        } => {
            crate::logging::warn(&format!(
                "PROVIDER_GUARDRAIL_EVENT session={:?} stop_reason={:?}",
                app.remote_session_id, stop_reason
            ));
            let label = stop_reason
                .as_deref()
                .filter(|r| !r.trim().is_empty())
                .unwrap_or("guardrail");
            // Mark the turn so the Done handler can count consecutive
            // guardrail stops and stop auto-poke/overnight loops that would
            // otherwise re-send the refused request forever.
            app.turn_guardrail_stopped = true;
            // Plain text prefix: U+1F6E1 shield renders poorly in some
            // terminals (kitty shows a narrow monochrome glyph).
            app.push_display_message(DisplayMessage::system(format!("[guardrail] {}", message)));
            app.set_status_notice(format!("Provider guardrail: {}", label));
            // Guardrail refusals are model-side policy stops: retrying the
            // same model usually refuses again, but a stronger model often
            // handles the same legitimate request. Offer a one-keypress
            // reroute to the strongest Anthropic route and resend. The offer
            // sets its own (more actionable) status notice when armed.
            app.offer_guardrail_reroute();
            true
        }
        ServerEvent::TurnState { .. }
        | ServerEvent::TurnStarted { .. }
        | ServerEvent::TurnEvent { .. } => false,
        ServerEvent::Done { id } => {
            let mut auto_poked = false;
            let mut completed_current_message = false;
            crate::logging::info(&format!(
                "Client received Done id={}, current_message_id={:?}",
                id, app.current_message_id
            ));
            // An accepted scoped turn can finish during connection setup,
            // before text, usage or MessageEnd. Its identity is authoritative
            // even if ConnectionPhase replaced the initial Streaming status.
            let has_resumed_turn_evidence = app.remote_turn_fence.active.is_some()
                || had_remote_resume_activity
                || app.stream_message_ended
                || app.has_streaming_footer_stats()
                || !app.streaming.streaming_text.is_empty()
                || !app.streaming_tool_calls.is_empty()
                || matches!(
                    app.status,
                    ProcessingStatus::Streaming | ProcessingStatus::RunningTool(_)
                );
            let completes_resumed_turn =
                app.current_message_id.is_none() && app.is_processing && has_resumed_turn_evidence;
            if app.current_message_id == Some(id) || completes_resumed_turn {
                session_persistence::flush_pending_improve_mode(app);
                app.cost.settle_remote_call();
                app.deferred_stream_done_id = None;
                // A delivery acknowledgement is not proof that an AI turn ran.
                // This catches hidden continuation dedup/no-op completions at
                // the boundary that originally looked like a successful stop.
                if app.remote_turn_fence.scoped()
                    && app.remote_turn_fence.active.is_none()
                    && app
                        .rate_limit_pending_message
                        .as_ref()
                        .is_some_and(|pending| {
                            pending.is_system && pending.system_reminder.is_some()
                        })
                {
                    app.log_recovery_event(
                        crate::logging::LogLevel::Warn,
                        "RECOVERY_CONTINUATION_NOT_ACCEPTED",
                        "done_without_turn_identity",
                    );
                }
                app.log_recovery_event(
                    crate::logging::LogLevel::Info,
                    "RECOVERY_TURN_SETTLED",
                    "done_received",
                );
                let elapsed = app.visible_turn_elapsed();
                let turn_duration_secs = elapsed.map(|d| d.as_secs_f32());
                app.remember_terminal_title_work();
                if completes_resumed_turn {
                    crate::logging::info(&format!(
                        "Treating Done id={} as completion for resumed remote activity",
                        id
                    ));
                }
                completed_current_message = true;
                app.clear_pending_remote_retry();
                app.reset_credential_failure_breaker();
                let ops = app.stream_buffer.flush();
                app.apply_stream_ops(ops);
                // The turn can finish with a reasoning region still open (the
                // model streamed reasoning but never sent ReasoningDone and never
                // began answer text). Close it as a hard message boundary so the
                // live-rendered reasoning is anchored/retained instead of being
                // silently stripped by `collapse_reasoning_for_commit` below.
                if app.reasoning_streaming {
                    app.close_reasoning_region(None);
                }
                app.pause_streaming_tps(false);
                if !app.streaming.streaming_text.is_empty() {
                    let content = app.take_streaming_text();
                    let content = app.collapse_reasoning_for_commit(content);
                    if !content.trim().is_empty() {
                        app.push_display_message(DisplayMessage {
                            role: "assistant".to_string(),
                            content,
                            tool_calls: vec![],
                            duration_secs: turn_duration_secs,
                            title: None,
                            tool_data: None,
                        });
                    }
                    app.push_turn_footer(turn_duration_secs);
                } else if app.has_streaming_footer_stats() || app.has_auto_pokes() {
                    app.push_turn_footer(turn_duration_secs);
                }
                crate::tui::mermaid::clear_streaming_preview_diagram();
                app.is_processing = false;
                app.status = ProcessingStatus::Idle;
                app.stream_message_ended = false;
                // Turn completed successfully; drop the saved prompt so a later
                // unrelated failure cannot restore stale text into the input box.
                app.last_submitted_input = None;
                app.processing_started = None;
                app.replay_processing_started_ms = None;
                app.replay_elapsed_override = None;
                app.remote_resume_activity = None;
                app.batch_progress = None;
                app.streaming_tool_calls.clear();
                app.current_message_id = None;
                app.thought_line_inserted = false;
                app.thinking_prefix_emitted = false;
                app.thinking_buffer.clear();
                remote.clear_pending();
                remote.reset_call_output_tokens_seen();
                app.note_runtime_memory_event_force("turn_completed", "remote_turn_finished");
                crate::process_memory::release_retained_heap_debounced(
                    "client_turn_completed",
                    std::time::Duration::from_secs(30),
                );
                auto_poked = app.schedule_turn_end_followups_after_response(
                    app.streaming.response_output.has_final_response(),
                );
                let mut stop_fields = app.recovery_log_fields("turn_end_policy");
                stop_fields.push(("completed_request_id", id.to_string()));
                stop_fields.push(("followup_scheduled", auto_poked.to_string()));
                crate::logging::event_info("RECOVERY_TURN_FOLLOWUP_DECISION", stop_fields);
                app.finish_visible_turn(elapsed, auto_poked);
                if !auto_poked && app.queued_messages.is_empty() {
                    app.maybe_offer_experience_feedback();
                    // A deliberate empty reply completed nothing worth an alert.
                    if !app.streaming.response_output.no_reply() {
                        app.maybe_notify_turn_complete(turn_duration_secs);
                    }
                }
            } else if app.is_processing {
                let is_stale = app.current_message_id.is_some_and(|mid| id < mid);
                if is_stale {
                    crate::logging::info(&format!(
                        "Ignoring stale Done id={} (current_message_id={:?}), likely from Subscribe/ResumeSession",
                        id, app.current_message_id
                    ));
                } else {
                    crate::logging::info(&format!(
                        "Ignoring unrelated Done id={} while processing current_message_id={:?}; preserving active/queued turn",
                        id, app.current_message_id
                    ));
                }
            }
            completed_current_message || auto_poked
        }
        ServerEvent::Error {
            id,
            message,
            retry_after_secs,
            server_resumes,
        } => {
            if app.fail_prompt_history_switch(id) {
                remote.mark_history_loaded();
            }
            if app.pending_agent_model_request_id == Some(id) {
                app.pending_agent_model_request_id = None;
                app.push_display_message(DisplayMessage::error(format!(
                    "Session agent model update failed: {message}"
                )));
                app.set_status_notice("Agent model update failed");
                return false;
            }
            let hosted_stop = crate::network_retry::hosted_turn_stop(&message);
            // Exhaustion can be reported again while the route switch is staged
            // or awaiting acknowledgement. It belongs to the failed route, not
            // a new turn: do not print it again or replace the held payload.
            if hosted_stop.is_none()
                && (app.pending_provider_failover.is_some()
                    || app.automatic_failover_stopped
                    || app.pending_automatic_failover_route.is_some()
                    || app.pending_automatic_failover_request_id.is_some()
                    || (app.pending_route_selection.is_some()
                        && app.pending_fallback_resend.is_some()))
                && (crate::provider::parse_failover_prompt_message(&message).is_some()
                    || jcode_provider_core::classify_failover_error_message(&message)
                        .should_failover())
            {
                return false;
            }
            if hosted_stop.is_none() {
                app.refresh_openai_usage_after_quota_error(&message);
            }
            let invalid_tool_calls_exhausted =
                message.starts_with(crate::agent::Agent::MALFORMED_TOOL_CALL_ERROR_PREFIX);
            // A server-initiated turn (scheduled task, swarm wake, DM) hit a
            // usage limit and the server will resume it at the reset. Settle
            // the adopted turn and say when it resumes. This client did not
            // send the turn, so it must not hold or resend anything itself.
            // Only the explicit `server_resumes` flag means that: an id-0
            // error with just a retry hint is terminal and shown normally.
            if !invalid_tool_calls_exhausted
                && server_resumes
                && let Some(resume_in) = retry_after_secs
            {
                let resume_in = resume_in.min(24 * 60 * 60);
                if app.current_message_id.is_none() {
                    app.handle_server_owned_usage_limit_resume(resume_in);
                    remote.reset_call_output_tokens_seen();
                } else {
                    // The user's own turn is in flight. The notice is about a
                    // different, server-owned turn: show it, but do not settle
                    // the user's turn or spend its retry budget.
                    app.push_display_message(DisplayMessage::system(
                        App::server_usage_limit_resume_notice(resume_in),
                    ));
                }
                return true;
            }
            // The server rejects a Message request with this error while its
            // previous turn is still running. This typically happens when a
            // reload/reconnect raced the turn-end dispatch: the history
            // activity snapshot said "idle", the client dequeued and sent a
            // queued follow-up, but the server-side turn had not actually
            // finished. Dropping the pending send here would silently lose the
            // user's queued message (issue #391). Instead, put it back on the
            // queue and re-adopt the running-turn state so queued prompts
            // dispatch once the real turn completes.
            if message == "Already processing a message"
                && app.current_message_id == Some(id)
                && recover_rejected_queued_continuation(app)
            {
                remote.clear_pending();
                app.current_message_id = None;
                if app.remote_turn_fence.scoped() && app.remote_turn_fence.active.is_none() {
                    // Done was already observed. The owner can still hold its
                    // finalization pin briefly, but no second terminal will
                    // arrive to release this queue. Retry from idle instead.
                    app.is_processing = false;
                    app.status = ProcessingStatus::Idle;
                    app.processing_started = None;
                    app.remote_resume_activity = None;
                    app.pending_queued_dispatch = false;
                    app.remote_queue_retry_not_before =
                        Some(Instant::now() + Duration::from_millis(100));
                    app.set_status_notice("Server finalizing; follow-up stays queued");
                    return true;
                }
                app.is_processing = true;
                app.status = ProcessingStatus::Thinking(Instant::now());
                app.processing_started.get_or_insert_with(Instant::now);
                app.last_stream_activity = Some(Instant::now());
                app.remote_resume_activity = Some(RemoteResumeActivity {
                    session_id: app.remote_session_id.as_deref().unwrap_or("").to_owned(),
                    observed_at: Instant::now(),
                    current_tool_name: None,
                });
                app.set_status_notice("Server still busy; follow-up stays queued");
                crate::logging::info(
                    "Server rejected queued continuation because a turn is still running; re-queued it and re-adopted the running turn",
                );
                return true;
            }
            errors::settle(
                app,
                remote,
                message,
                retry_after_secs,
                invalid_tool_calls_exhausted,
                usage_recovery,
            )
        }

        _ => false,
    }
}
