// Purpose: Poll client services, progress streaming and coordinate pending route and session changes.
// Invariants: Keep deferred completion tied to its turn and gate follow-ups behind route confirmation and handoff state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/catchup.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/idle_heap_release.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/poll.rs
// ├── crates/jcode-tui/src/tui/app/justrust_status.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/oauth_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick/idle.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_keybindings.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/update_sim.rs
// ├── crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/window_visibility.rs
// └── crates/jcode-tui/src/tui/workspace_client.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests/rejections.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/account_switch_retry.rs
// └── crates/jcode-tui/src/tui/app/usage_reset_widget_tests.rs
use super::*;

mod idle;
pub(in crate::tui::app) async fn handle_tick(app: &mut App, remote: &mut RemoteConnection) -> bool {
    if app.cloud_environment_idle_clear_due()
        && let Err(error) = app.prepare_cloud_environment(remote).await
    {
        crate::logging::warn(&format!(
            "Could not clear expired cloud resource tools: {error}"
        ));
    }
    app.expire_presumed_focus();
    crate::tui::window_visibility::poll(app.client_focused(), app.is_processing);
    app.refresh_terminal_title_metrics();
    app.sync_herdr_agent_state();
    crate::tui::ui::set_frame_input_attribution(crate::tui::ui::FrameInputAttribution {
        event: Some("tick".to_string()),
        scroll_delta: None,
        model_picker_open: app
            .inline_interactive_state
            .as_ref()
            .is_some_and(|state| state.kind == crate::tui::PickerKind::Model),
    });
    let mut needs_redraw = crate::tui::periodic_redraw_required(app)
        | crate::tui::terminal_events::theme_redraw_pending();
    needs_redraw |= app.poll_jarvis_speech_error();
    needs_redraw |= app.poll_jarvis_listening(remote).await;
    needs_redraw |= app.poll_pending_startup_transcript();
    if app.is_remote_client()
        && !app.is_replay
        && crate::tui::ui::header::poll_openai_key_budget(app)
    {
        crate::tui::ui::prepare::invalidate_header_prep_cache();
        needs_redraw = true;
    }
    app.expire_remote_usage_hold();
    if app
        .usage_reset
        .limit_wait
        .is_some_and(|(reset, _)| app.rate_limit_reset != Some(reset))
    {
        app.usage_reset.limit_wait = None;
    }
    if remote.has_loaded_history()
        && let Err(error) = remote
            .poll_account_usage_for_focus(
                app.client_focused(),
                app.usage_reset.limit_wait.is_some(),
            )
            .await
    {
        crate::logging::warn(&format!("Failed to request daemon account usage: {error}"));
    }
    needs_redraw |= app.retire_expired_status_notice();
    needs_redraw |= app.refresh_tasks_dialog();
    crate::tui::app::tasks_dialog_stop::refresh_provider_tasks(app, remote).await;
    needs_redraw |= app.poll_usage_reset();
    needs_redraw |= app.poll_cloud_job();
    if app.take_cloud_remote_interrupt() {
        if let Err(error) = remote.cancel_with_reason("cloud_handoff_ready").await {
            crate::logging::warn(&format!(
                "Failed to interrupt turn for cloud handoff: {error}"
            ));
        }
        needs_redraw = true;
    }
    if let Some((provider, account)) = app.usage_reset.invalidate_account.take() {
        let sent = match provider {
            crate::tui::app::usage_reset::Provider::OpenAi => {
                remote.invalidate_openai_usage(account).await
            }
            crate::tui::app::usage_reset::Provider::Claude => {
                remote.invalidate_anthropic_usage(account).await
            }
        };
        match sent {
            Ok(id) => {
                app.usage_reset.invalidate_requests.insert(id, Some(Instant::now()));
            }
            Err(error) => app.push_display_message(DisplayMessage::error(format!(
                "Reset result is unchanged, but the daemon usage cache could not be refreshed: {error}. Reconnect to refresh daemon state."
            ))),
        }
        needs_redraw = true;
    }
    let mut refresh_timed_out = false;
    for sent_at in app.usage_reset.invalidate_requests.values_mut() {
        if sent_at.is_some_and(|sent| sent.elapsed() >= Duration::from_secs(10)) {
            // Retain the ID so a late control acknowledgement never ends an agent turn.
            *sent_at = None;
            refresh_timed_out = true;
        }
    }
    if refresh_timed_out {
        app.push_display_message(DisplayMessage::system(
            "Reset result is unchanged, but the daemon usage refresh has not been acknowledged. Reconnect if usage stays stale.".to_string(),
        ));
        needs_redraw = true;
    }
    needs_redraw |= app.poll_ssh_login(remote).await;
    needs_redraw |= app.poll_experience_feedback();
    needs_redraw |= app.poll_oauth_account_telemetry();
    needs_redraw |= app.poll_account_picker_usage();
    needs_redraw |= app.poll_ssh_login_onboarding();
    needs_redraw |= app.flush_pending_resize_redraw();
    app.maybe_capture_runtime_memory_heartbeat();
    app.maybe_release_idle_heap();
    needs_redraw |= app.poll_idle_hibernation();
    if std::mem::take(&mut app.idle_hibernation.history_reload_needed) {
        // A discarded transcript or unusable delta needs a full replay. The
        // ordinary request leaves history loaded, so the reply gets discarded.
        match remote.refresh_ssh_history().await {
            Ok(_) => {
                app.begin_remote_history_wait();
                app.set_status_notice("Reloading transcript…");
            }
            Err(err) => crate::logging::warn(&format!("Transcript reload failed: {err}")),
        }
        needs_redraw = true;
    } else {
        // Run before any queue/turn gate can return on missing history.
        needs_redraw |= recover_stuck_remote_history(app, remote).await;
    }
    // Catalog replies also use History. Never queue one ahead of a replay.
    if app.model_catalog_after_history && remote.has_loaded_history() {
        app.model_catalog_after_history = false;
        if let Err(error) = remote.request_model_catalog().await {
            crate::logging::warn(&format!(
                "Failed to hydrate model routes after History: {error}"
            ));
        }
    }
    // Surface the cold-cache transcript warning the moment the TTL expires
    // while idle, not only when the next request starts.
    needs_redraw |= app.maybe_push_idle_cold_cache_warning();
    needs_redraw |= app.progress_copy_selection_edge_autoscroll();
    app.progress_mouse_scroll_animation();
    needs_redraw |= app.update_pinned_images_auto_hide();
    // Dissolve stale (off-screen) reasoning traces with zero visible motion.
    needs_redraw |= app.gc_offscreen_reasoning_traces();
    needs_redraw |= app.maybe_backfill_expanded_prompt_history();
    needs_redraw |= terminal::dispatch_compacted_history_load(app, remote).await;
    // Adopt the resolved scroll position once a frame containing newly loaded
    // older history has rendered, so manual scrolling resumes seamlessly.
    needs_redraw |= app.reconcile_history_anchor();
    // Same for a resize: adopt the resolved row once the rewrap has rendered.
    needs_redraw |= app.reconcile_resize_anchor();
    // Reveal buffered streaming text at the smooth paced rate on each tick, the
    // same as the local turn loop. When Done arrived with a backlog, leave one
    // rendered live frame after the final reveal before committing the turn.
    let stream_backlog_was_empty = app.stream_buffer.is_empty();
    let ops = app.stream_buffer.flush_smooth_frame();
    if app.apply_stream_ops(ops) {
        needs_redraw = true;
    }
    if stream_backlog_was_empty
        && app.stream_buffer.is_empty()
        && let Some(id) = app.deferred_stream_done_id.take()
    {
        let event = crate::protocol::ServerEvent::Done { id };
        let event = match app.deferred_stream_done_identity.clone() {
            Some(identity) => crate::protocol::ServerEvent::TurnEvent {
                usage_recovery: None,
                identity,
                event: Box::new(event),
            },
            None => event,
        };
        needs_redraw |= app.handle_server_event(event, remote);
    }

    if remote.has_loaded_history()
        && app.remote_todos_refresh_due()
        && let Err(error) = remote.request_todos().await
    {
        crate::logging::warn(&format!("Remote todo refresh failed: {error}"));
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
    needs_redraw |= app.refresh_keybindings_if_config_reloaded();
    needs_redraw |= app.maybe_progress_provider_failover_countdown();
    // The countdown stages the switch; send it here (keys are not involved).
    // The failed turn is resent once the server confirms with ModelChanged.
    if let Some(spec) = app.pending_model_switch.take() {
        match remote.set_model(&spec).await {
            Ok(_) => app.remote_model_switch_in_flight = true,
            Err(error) => {
                app.pending_fallback_resend = None;
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to request model switch: {}",
                    error
                )));
                app.set_status_notice("Model switch failed");
            }
        }
        needs_redraw = true;
    }
    // The reply rebuilds the open picker via `refresh_open_model_picker_after_catalog_update`.
    if app.take_stale_model_routes_fetch()
        && let Err(error) = remote.request_model_catalog().await
    {
        crate::logging::warn(&format!(
            "Failed to refetch stale model routes for /model: {error}"
        ));
    }

    let _ = check_debug_command(app, remote).await;

    if app.pending_automatic_failover_request_id.is_some()
        && app
            .pending_automatic_failover_started
            .is_some_and(|started| started.elapsed() >= Duration::from_secs(30))
    {
        fail_pending_automatic_failover(app, "Timed out waiting for route confirmation");
        return true;
    }
    let had_failover_countdown = app.pending_provider_failover.is_some();
    needs_redraw |= app.maybe_progress_provider_failover_countdown();
    if had_failover_countdown || app.pending_automatic_failover_route.is_some() {
        if app.pending_automatic_failover_request_id.is_none()
            && let Some(selection) = app.pending_automatic_failover_route.take()
        {
            app.pending_model_switch = None;
            match remote
                .set_route_selection_for_failover(selection.clone())
                .await
            {
                Ok(id) => {
                    app.pending_automatic_failover_request_id = Some(id);
                    app.pending_automatic_failover_started = Some(Instant::now());
                    app.pending_automatic_failover_route = Some(selection);
                    app.remote_model_switch_in_flight = true;
                    forward_pending_reasoning_effort(app, remote).await;
                }
                Err(error) => {
                    if let Some(payload) = app.pending_fallback_resend.take() {
                        app.restore_failover_payload(payload);
                    }
                    app.push_display_message(DisplayMessage::error(format!(
                        "Auto-switch failed: {}",
                        App::compact_provider_failure(&error.to_string())
                    )));
                    app.set_status_notice("Model switch failed");
                }
            }
        }
        // No queued continuation or retry may race the cancellable countdown
        // or the route acknowledgement that must precede its resend.
        return true;
    }

    if app.pending_fallback_resend.is_some()
        && (app.remote_model_switch_in_flight || app.pending_route_selection.is_some())
    {
        return needs_redraw;
    }

    if app.cloud_handoff_blocks_work() {
        return needs_redraw;
    }

    if app.hold_swarm_navigation_until_ready(remote.has_loaded_history()) {
        return needs_redraw;
    }
    if !app.is_processing
        && app.prompt_history_scope.switch_request.is_none()
        && !app.ssh_sessions.is_switch_pending()
    {
        if let Some(request) = app.take_pending_catchup_resume() {
            match app.resume_session(remote, &request.target_session_id).await {
                Ok(()) => {
                    let label = crate::id::extract_session_name(&request.target_session_id)
                        .map(|name| name.to_string())
                        .unwrap_or_else(|| request.target_session_id.clone());
                    let show_brief = request.show_brief;
                    app.begin_in_flight_catchup_resume(request);
                    app.set_status_notice(if show_brief {
                        format!("Catch Up → {}", label)
                    } else {
                        format!("Back → {}", label)
                    });
                    return true;
                }
                Err(err) => {
                    app.cancel_prompt_history_switch();
                    app.clear_in_flight_catchup_resume();
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to switch Catch Up session: {}",
                        err
                    )));
                    needs_redraw = true;
                }
            }
        }

        if let Some(target_session) = app.workspace_client.take_pending_resume_session() {
            match app.resume_session(remote, &target_session).await {
                Ok(()) => {
                    let label = crate::id::extract_session_name(&target_session)
                        .map(|name| name.to_string())
                        .unwrap_or(target_session);
                    app.set_status_notice(format!("Workspace → {}", label));
                    return true;
                }
                Err(err) => {
                    app.cancel_prompt_history_switch();
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to switch workspace session: {}",
                        err
                    )));
                    needs_redraw = true;
                }
            }
        }
    }

    idle::dispatch_idle_work(app, remote, needs_redraw).await
}
