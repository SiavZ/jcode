// Purpose: Drive local turns alongside terminal input, ticks and usage settlement.
// Invariants: Drain only bounded input bursts and consume the merged usage snapshot before another provider call.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/migration.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/idle_heap_release.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/justrust_status.rs
// ├── crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-tui/src/tui/app/local/background_delivery_tests.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/local/usage.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/oauth_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_overnight.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_keybindings.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-tui/src/tui/app/update_sim.rs
// ├── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/window_visibility.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/local/background_delivery_tests.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/final_response_followup.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/queued_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/startup_update_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/panel_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/session_commands_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/todo_confidence.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03_turn_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
// ├── crates/jcode-tui/src/tui/app/tests/usage_limit_resume.rs
// └── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
use super::{App, DisplayMessage, ProcessingStatus, is_context_limit_error};
use crate::bus::{
    BackgroundTaskCompleted, BackgroundTaskProgressEvent, BusEvent, InputShellCompleted,
    ManualToolCompleted, UiActivity, UiActivityKind,
};
use crate::message::{
    ContentBlock, Message, Role, background_task_status_notice,
    format_background_task_notification_markdown,
};
use crate::session::StoredDisplayRole;
use crate::tui::terminal_events::EventStream;
use anyhow::Result;
use crossterm::event::{Event, KeyEventKind};
use ratatui::DefaultTerminal;
use std::time::{Duration, Instant};
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::RecvError;

mod background;
mod events;
// The turn loop settles usage in `settle_local_call`; only accounting tests call this.
#[cfg(test)]
mod usage;
pub(super) use events::{handle_bus_event, handle_ui_activity};
#[cfg(test)]
pub(super) use usage::finish_call_usage;

pub(super) async fn process_turn_with_input(
    app: &mut App,
    terminal: &mut DefaultTerminal,
    event_stream: &mut EventStream,
    bus_receiver: &mut Receiver<BusEvent>,
) {
    match app
        .run_turn_interactive(terminal, event_stream, Some(bus_receiver))
        .await
    {
        Ok(()) => {
            app.last_stream_error = None;
            app.local_usage_limit_resume_attempts = 0;
            app.last_submitted_input = None;
        }
        Err(error) => {
            let err_str = crate::util::format_error_chain(&error);
            if super::is_request_payload_too_large_error(&err_str) {
                if !app
                    .try_recover_payload_too_large_and_retry(terminal, event_stream)
                    .await
                {
                    app.handle_turn_error(err_str);
                }
            } else if is_context_limit_error(&err_str) {
                if !app.try_auto_compact_and_retry(terminal, event_stream).await {
                    app.handle_turn_error(err_str);
                }
            } else {
                app.handle_turn_error(err_str);
            }
        }
    }

    if app.cloud_handoff_blocks_work() {
        finish_turn(app);
        app.poll_cloud_job();
        return;
    }

    if app.pending_queued_dispatch {
        finish_turn(app);
        return;
    }

    // A quota hold remains the same logical turn. Do not queue pokes or
    // drain user followups while waiting, or after its resume budget trips.
    if app.local_usage_limit_resume_attempts > 0 {
        finish_turn(app);
        return;
    }
    // Commands queued with Ctrl+Enter run before queued prompts, matching the
    // remote dispatcher. If one starts its own turn, the prompts wait for it.
    if !app.queued_commands.is_empty() {
        app.is_processing = false;
        app.status = ProcessingStatus::Idle;
        super::input::run_queued_commands_local(app);
        if app.pending_turn || app.is_processing {
            finish_turn(app);
            return;
        }
    }

    app.process_queued_messages(terminal, event_stream).await;
    finish_turn(app);
}

pub(super) fn handle_tick(app: &mut App) -> bool {
    let reset_redraw = app.poll_usage_reset() | app.poll_cloud_job();
    app.expire_presumed_focus();
    crate::tui::window_visibility::poll(app.client_focused(), app.is_processing);
    app.refresh_terminal_title_metrics();
    app.sync_herdr_agent_state();
    // Liveness breadcrumb: if the UI loop wedges, the watchdog reports this as
    // the last phase that made progress.
    crate::logging::watchdog::beat("tui.idle_tick");
    // The decorative animation must still request redraws here: the run loops
    // decide *how* to paint (cheap animation-only repaint vs full frame) at the
    // draw site. Excluding it here instead would mean animation ticks request
    // no paint at all, which drops the animation to whatever unrelated events
    // happen to trigger (~4fps in practice).
    let mut needs_redraw = reset_redraw
        | crate::tui::periodic_redraw_required(app)
        | crate::tui::terminal_events::theme_redraw_pending();
    needs_redraw |= app.poll_experience_feedback();
    needs_redraw |= app.poll_oauth_account_telemetry();
    needs_redraw |= app.poll_account_picker_usage();
    needs_redraw |= app.poll_local_usage_limit_recovery();
    needs_redraw |= app.retire_expired_status_notice();
    needs_redraw |= app.flush_pending_resize_redraw();
    app.maybe_capture_runtime_memory_heartbeat();
    app.maybe_release_idle_heap();
    needs_redraw |= app.poll_idle_hibernation();
    // Surface the cold-cache transcript warning the moment the TTL expires
    // while idle, not only when the next request starts.
    needs_redraw |= app.maybe_push_idle_cold_cache_warning();
    needs_redraw |= app.progress_copy_selection_edge_autoscroll();
    app.progress_mouse_scroll_animation();
    needs_redraw |= app.update_pinned_images_auto_hide();
    // Dissolve stale (off-screen) reasoning traces with zero visible motion.
    needs_redraw |= app.gc_offscreen_reasoning_traces();
    needs_redraw |= app.maybe_backfill_expanded_prompt_history();
    // Adopt the resolved scroll position once a frame containing newly loaded
    // older history has rendered, so manual scrolling resumes seamlessly.
    needs_redraw |= app.reconcile_history_anchor();
    // Same for a resize: adopt the resolved row once the rewrap has rendered.
    needs_redraw |= app.reconcile_resize_anchor();
    if app.submit_input_on_startup && !app.is_processing && !app.cloud_handoff_blocks_work() {
        app.submit_input_on_startup = false;
        app.submit_input();
        needs_redraw = true;
    }
    if !app.is_processing
        && !app.pending_queued_dispatch
        && !app.queued_commands.is_empty()
        && !app.cloud_handoff_blocks_work()
    {
        super::input::run_queued_commands_local(app);
        needs_redraw = true;
    }
    if !app.is_processing
        && !app.pending_turn
        && !app.cloud_handoff_blocks_work()
        && app.has_pending_cloud_recovery()
    {
        app.pending_queued_dispatch = true;
        needs_redraw = true;
    }
    let ops = app.stream_buffer.flush();
    if app.apply_stream_ops(ops) {
        needs_redraw = true;
    }
    needs_redraw |= app.refresh_todos_view_if_needed();
    needs_redraw |= app.refresh_todo_card_if_needed();
    needs_redraw |= app.refresh_completed_todo_report(false);
    needs_redraw |= app.refresh_pinned_todos_if_needed();
    needs_redraw |= app.refresh_justrust_status();
    needs_redraw |= app.sync_wait_ratio.sample(&app.status);
    needs_redraw |= app.prune_irrelevant_background_tasks();
    needs_redraw |= app.refresh_side_panel_linked_content_if_due();
    needs_redraw |= app.poll_model_picker_load();
    needs_redraw |= app.poll_session_picker_load();
    needs_redraw |= app.poll_session_picker_presence();
    needs_redraw |= app.poll_session_picker_search_submission();
    needs_redraw |= app.onboarding_tick();
    needs_redraw |= app.progress_update_simulator();
    needs_redraw |= app.poll_compaction_completion();
    needs_redraw |= app.maybe_refresh_overnight_display_card();
    needs_redraw |= super::commands::poll_local_transfer_prepare(app);
    needs_redraw |= super::commands::maybe_begin_pending_local_transfer(app);
    needs_redraw |= app.maybe_progress_provider_failover_countdown();
    app.check_debug_command();
    needs_redraw |= app.check_stable_version();
    needs_redraw |= app.refresh_keybindings_if_config_reloaded();
    needs_redraw |= app.maybe_finish_background_client_reload();
    needs_redraw |= app.maybe_hot_reload_onto_new_binary();
    if app.pending_migration.is_some() && !app.is_processing && !app.cloud_handoff_blocks_work() {
        app.execute_migration();
        needs_redraw = true;
    }
    if let Some(reset_time) = app.rate_limit_reset
        && !app.cloud_handoff_blocks_work()
        && std::time::Instant::now() >= reset_time
    {
        app.rate_limit_reset = None;
        let account_change_resend = app.account_change_resend_at.take() == Some(reset_time);
        let queued_count = app.queued_messages.len();
        if !account_change_resend {
            let msg = if queued_count > 0 {
                format!("✓ Rate limit reset. Retrying... (+{} queued)", queued_count)
            } else {
                "✓ Rate limit reset. Retrying...".to_string()
            };
            app.push_display_message(DisplayMessage::system(msg));
        }
        app.pending_turn = true;
        needs_redraw = true;
    }

    needs_redraw
}

pub(super) fn handle_terminal_event(
    app: &mut App,
    terminal: &mut DefaultTerminal,
    event: Option<std::result::Result<Event, std::io::Error>>,
) -> Result<bool> {
    crate::logging::watchdog::beat("tui.terminal_event");
    let mut needs_redraw = apply_terminal_event(app, terminal, event)?;
    const MAX_DRAINED_EVENTS_PER_WAKE: usize = 32;
    for _ in 0..MAX_DRAINED_EVENTS_PER_WAKE {
        if let Ok(Some(event)) = crate::tui::terminal_events::try_read() {
            needs_redraw |= apply_terminal_event(app, terminal, Some(Ok(event)))?;
        } else {
            break;
        }
    }
    Ok(needs_redraw)
}

fn apply_terminal_event(
    app: &mut App,
    _terminal: &mut DefaultTerminal,
    event: Option<std::result::Result<Event, std::io::Error>>,
) -> Result<bool> {
    match event {
        Some(Ok(Event::FocusGained)) => {
            crate::tui::reapply_configured_terminal_modes_after_focus();
            let redraw = app.set_client_focused(true);
            app.note_client_focus(true);
            Ok(redraw)
        }
        Some(Ok(Event::FocusLost)) => {
            app.set_client_focused(false);
            Ok(false)
        }
        Some(Ok(Event::Key(key))) => {
            let key = jcode_tui_core::korean_input::normalize_key_event(key);
            crate::tui::ui::note_key_event_read();
            app.note_client_interaction();
            let before_release =
                (key.kind == KeyEventKind::Release).then(|| app.key_release_visible_state());
            app.update_copy_badge_key_event(key);
            app.observe_voice_key_release(&key);
            if app.handle_voice_key_event(&key) {
                // Voice keys work from every screen and never type.
            } else if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                app.handle_key_press_event(key)?;
            }
            Ok(before_release.is_none_or(|before| before != app.key_release_visible_state()))
        }
        Some(Ok(Event::Paste(text))) => {
            app.note_client_interaction();
            app.handle_paste(text);
            Ok(true)
        }
        Some(Ok(Event::Mouse(mouse))) => {
            if matches!(mouse.kind, crossterm::event::MouseEventKind::Moved) {
                return Ok(false);
            }
            app.note_client_interaction();
            app.handle_mouse_event(mouse);
            Ok(true)
        }
        Some(Ok(Event::Resize(_, _))) => Ok(app.should_redraw_after_resize()),
        _ => Ok(false),
    }
}

pub(super) fn finish_turn(app: &mut App) {
    app.remember_terminal_title_work();
    let elapsed = app.visible_turn_elapsed();
    app.is_processing = false;
    app.status = ProcessingStatus::Idle;
    app.stream_message_ended = false;
    app.processing_started = None;
    app.interleave_message = None;
    app.pending_soft_interrupts.clear();
    app.pending_soft_interrupt_requests.clear();
    app.thought_line_inserted = false;
    app.thinking_prefix_emitted = false;
    app.thinking_buffer.clear();
    app.note_runtime_memory_event_force("turn_completed", "local_turn_finished");
    let stopped = app
        .last_stream_error
        .as_deref()
        .and_then(crate::network_retry::hosted_turn_stop)
        .is_some();
    let followup_scheduled = !stopped
        && app.local_usage_limit_resume_attempts == 0
        && app.schedule_turn_end_followups_after_response(
            app.last_stream_error.is_none() && app.streaming.response_output.has_final_response(),
        );
    app.finish_visible_turn(elapsed, followup_scheduled);
    if !followup_scheduled && !app.pending_queued_dispatch && app.queued_messages.is_empty() {
        app.maybe_offer_experience_feedback();
        app.maybe_notify_turn_complete(elapsed.map(|d| d.as_secs_f32()));
    }
    let _ = super::commands::maybe_begin_pending_local_transfer(app);
}

#[cfg(test)]
mod background_delivery_tests;
