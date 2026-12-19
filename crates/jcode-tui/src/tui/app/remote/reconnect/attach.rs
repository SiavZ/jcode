// Purpose: Reconcile reload hints, restored history and pending work after a connection succeeds.
// Invariants: Use retained history only for an eligible same-session reconnect and request authoritative state when needed.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/runtime_identity.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// └── crates/jcode-tui/src/tui/app/remote_tests/reload.rs
use super::*;

pub(in crate::tui::app) async fn handle_post_connect<B: ratatui::backend::Backend>(
    app: &mut App,
    terminal: &mut ratatui::Terminal<B>,
    remote: &mut RemoteConnection,
    state: &mut RemoteRunState,
    session_to_resume: Option<&str>,
) -> Result<PostConnectOutcome> {
    if app.rewind_ui.list_request.is_some() || app.rewind_ui.restore_request.is_some() {
        let restore_pending = app.rewind_ui.restore_request.is_some();
        app.invalidate_rewind_ui();
        // A pending restore already reported its unknown outcome.
        if !restore_pending {
            app.set_status_notice("Reconnected; reopen /rewind to refresh checkpoints.");
        }
    }
    crate::logging::info(&format!(
        "Reload check: session_to_resume={:?}, remote_session_id={:?}, reconnect_attempts={}",
        session_to_resume, app.remote_session_id, state.reconnect_attempts
    ));
    let hints = load_reload_reconnect_hints(app, session_to_resume);
    let has_reload_ctx_for_session = hints.reload_ctx_for_session.is_some();
    if state.reconnect_attempts > 0 {
        if let Some(disconnect_start) = state.disconnect_start {
            crate::logging::info(&format!(
                "Reload reconnect succeeded after {}ms (attempts={})",
                disconnect_start.elapsed().as_millis(),
                state.reconnect_attempts
            ));
        }
        if app.reload_info.is_empty()
            && let Some(ctx) = hints.reload_ctx_for_session.as_ref()
        {
            app.reload_info.push(ctx.reconnect_notice_line());
        }

        let must_reload_client = !crate::tui::is_ssh_remote()
            && (state.server_reload_in_progress || app.has_newer_binary());

        if must_reload_client {
            app.push_display_message(DisplayMessage::system(
                "Server reloaded. Reloading client binary...".to_string(),
            ));
            terminal
                .draw(|frame| crate::tui::ui::draw(frame, app))
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
            // Resolve the real session id (see `reload_handoff_session_id`):
            // prefer the live id, then a deferred-history id, then the launch
            // resume target, and only fabricate as a last resort. Fabricating
            // eagerly here was the root cause of issue #328.
            let session_id = app.reload_handoff_session_id();
            if (has_reload_ctx_for_session || !app.reload_info.is_empty())
                && let Ok(jcode_dir) = crate::storage::jcode_dir()
            {
                let marker = jcode_dir.join(format!("client-reload-pending-{}", session_id));
                let info = if app.reload_info.is_empty() {
                    "reload".to_string()
                } else {
                    app.reload_info.join("\n")
                };
                let _ = std::fs::write(&marker, &info);
                crate::logging::info(&format!(
                    "Wrote client-reload-pending marker for {} before re-exec",
                    session_id
                ));
            }
            app.save_input_for_reload(&session_id);
            crate::tui::app::remote::server_events::record_auto_reload_attempt();
            app.reload_requested = Some(session_id);
            app.should_quit = true;
            return Ok(PostConnectOutcome::Quit);
        }

        if !app.reload_info.is_empty() {
            app.push_display_message(DisplayMessage::system(app.reload_info.join(" · ")));
        } else if has_reload_ctx_for_session {
            app.push_display_message(DisplayMessage::system(
                "Reload context restored.".to_string(),
            ));
        }
    }

    let reload_ctx_available = hints.reload_ctx_for_session.is_some();
    let history_already_loaded = remote.has_loaded_history();
    let reload_reconnect_needs_server_history = state.server_reload_in_progress
        && !reload_ctx_available
        && !hints.has_client_reload_marker
        && !history_already_loaded;
    let same_session_reload_fast_path = !crate::tui::is_ssh_remote()
        && should_use_same_session_fast_path(
            state.reconnect_attempts > 0,
            session_to_resume,
            app.remote_session_id.as_deref(),
            !app.display_messages.is_empty(),
            reload_reconnect_needs_server_history,
        );

    if reload_reconnect_needs_server_history {
        app.pending_reload_reconnect_status = Some(PendingReloadReconnectStatus::AwaitingHistory {
            session_id: session_to_resume.map(str::to_string),
        });
        app.push_display_message(DisplayMessage::system(
            "Reload complete - checking restored history to decide whether continuation is needed."
                .to_string(),
        ));
        ReloadContext::log_recovery_outcome(
            "tui_reconnect",
            session_to_resume.unwrap_or("unknown"),
            "deferred",
            "reload reconnect without local reload context; waiting for server history payload to determine continuation",
        );
    }

    if same_session_reload_fast_path
        || hints.has_client_reload_marker
        || (reload_ctx_available && history_already_loaded)
    {
        finalize_reload_reconnect(app, session_to_resume, hints, state.reconnect_attempts > 0);
    } else if reload_ctx_available {
        ReloadContext::log_recovery_outcome(
            "tui_reconnect",
            session_to_resume.unwrap_or("unknown"),
            "deferred",
            "waiting for server history payload to deliver reload recovery directive",
        );
        app.reload_info.clear();
    }

    state.reconnect_attempts = 0;
    state.initial_server_start = false;
    state.server_reload_in_progress = false;

    if same_session_reload_fast_path {
        crate::logging::info(
            "Same-session reload fast path: skipping blocking History wait and reusing local display state",
        );
        remote.mark_history_loaded();
        app.clear_remote_startup_phase();
        app.clear_remote_history_wait();
    } else if !remote.has_loaded_history() {
        app.set_remote_startup_phase(crate::tui::app::RemoteStartupPhase::LoadingSession);
        // Start a fresh history-recovery budget for this connection so the
        // watchdog can re-request the bootstrap History payload if it never
        // arrives (otherwise the session is stuck on "loading session…" until
        // the user runs /restart).
        app.begin_remote_history_wait();
    } else {
        app.clear_remote_startup_phase();
        app.clear_remote_history_wait();
    }

    // Hydrate route metadata as part of connection bootstrap, not when the
    // user opens `/model`. History intentionally carries names only, so without
    // this follow-up the public picker exposes generic `remote-catalog` rows.
    // Request ordering keeps the authoritative History snapshot ahead of this
    // expanded catalog response on a newly connected transport.
    // Claude Code asks about servers a project config file adds before they
    // run; this silent `/mcp` check opens that prompt only when one is waiting.
    if !app.mcp_approval_checked {
        app.mcp_approval_checked = true;
        crate::tui::app::dialog_actions::send_mcp_command(app, remote, Vec::new()).await;
    }

    //
    // The catalog is ~1MB. Requesting it alongside the bootstrap made every
    // reconnecting client compete with every other client's History during a
    // reload storm. Wait for History first; the tick sends it once loaded.
    if remote.has_loaded_history() {
        if let Err(error) = remote.request_model_catalog().await {
            crate::logging::warn(&format!(
                "Failed to hydrate model routes during remote bootstrap: {error}"
            ));
        }
    } else {
        app.model_catalog_after_history = true;
    }

    if let Some(model_spec) = app.take_pending_initial_model_spec() {
        crate::logging::info(&format!(
            "Applying CLI-requested initial model on remote session: {model_spec}"
        ));
        if let Err(error) = remote.set_model(&model_spec).await {
            crate::logging::warn(&format!(
                "Failed to apply CLI-requested initial model '{model_spec}': {error}"
            ));
        }
    }

    // Dispatch restored work once the server history is in place. This must
    // also cover a pending startup submission (e.g. a headed swarm spawn whose
    // initial prompt was staged into `app.input` with `submit_input_on_startup`),
    // not just queued follow-ups. Without this, a freshly spawned visible agent
    // would show its prompt in the input box but never actually submit it,
    // because `process_remote_followups` (the only production dispatcher) was
    // never invoked post-connect. See issues #267/#268/#76.
    if !app.is_processing && (app.has_queued_followups() || app.has_pending_startup_submission()) {
        crate::logging::info(
            "Post-connect has queued followups or startup submission; dispatching immediately",
        );
        if app.pending_queued_dispatch {
            crate::logging::info(
                "Clearing deferred queued-dispatch flag during post-connect so restored followups continue immediately",
            );
            app.pending_queued_dispatch = false;
        }
        process_remote_followups(app, remote).await;
    }

    Ok(PostConnectOutcome::Ready)
}
