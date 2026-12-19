// Purpose: Wait for reload handoff and recover a failed local server when eligible.
// Invariants: Honor active startup and live socket evidence before respawning. Avoid local recovery for SSH sessions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect/recovery.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server_spawn.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [runtime]
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect/recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// └── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
use super::*;

pub(super) async fn wait_for_reload_handoff_before_reconnect(
    app: &mut App,
    terminal: &mut DefaultTerminal,
    event_stream: &mut EventStream,
    state: &mut RemoteRunState,
) -> Result<Option<ConnectOutcome>> {
    if !reload_handoff_active(state) {
        return Ok(None);
    }

    // The marker stays `SocketReady` for up to RELOAD_MARKER_MAX_AGE after a
    // reload completes. Any client launched in that window would otherwise
    // flash "Waiting for reload handoff..." (an extra notice row that shoved
    // the layout) even though the replacement server is already serving.
    if !state.server_reload_in_progress
        && crate::server::recent_reload_state(RELOAD_MARKER_MAX_AGE)
            .is_some_and(|marker| marker.phase == crate::server::ReloadPhase::SocketReady)
    {
        return Ok(None);
    }

    state.disconnect_start.get_or_insert_with(Instant::now);
    app.set_remote_startup_phase(crate::tui::app::RemoteStartupPhase::WaitingForReload);
    app.set_status_notice("Waiting for reload handoff...");
    let detail = state
        .last_disconnect_reason
        .as_deref()
        .unwrap_or("server reload in progress");
    set_disconnect_status_message(app, state, reload_wait_status_message(app, state, detail));
    terminal.draw(|frame| crate::tui::ui::draw(frame, app))?;

    let socket_path = crate::server::socket_path();
    match crate::server::inspect_reload_wait_status(
        &socket_path,
        RELOAD_MARKER_MAX_AGE,
        state.last_reload_pid,
    )
    .await
    {
        crate::server::ReloadWaitStatus::Ready => {
            crate::logging::info(&format!(
                "Reconnect reload handoff: ready before next connect attempt (state={})",
                crate::server::reload_state_summary(RELOAD_MARKER_MAX_AGE)
            ));
            Ok(None)
        }
        crate::server::ReloadWaitStatus::Failed(detail) => {
            crate::logging::warn(&format!(
                "Reconnect reload handoff pre-check: failed detail={:?} state={}",
                detail,
                crate::server::reload_state_summary(RELOAD_MARKER_MAX_AGE)
            ));
            let detail = detail.unwrap_or_else(|| {
                "reload failed before the replacement server became ready; starting replacement server"
                    .to_string()
            });
            if recover_reloading_server(app, terminal, state, &detail).await? {
                Ok(Some(ConnectOutcome::Retry))
            } else {
                Ok(None)
            }
        }
        crate::server::ReloadWaitStatus::Idle => {
            crate::logging::warn(&format!(
                "Reconnect reload handoff pre-check: idle without ready server state={}",
                crate::server::reload_state_summary(RELOAD_MARKER_MAX_AGE)
            ));
            if recover_reloading_server(
                app,
                terminal,
                state,
                "reload ended without a ready replacement server; starting replacement server",
            )
            .await?
            {
                Ok(Some(ConnectOutcome::Retry))
            } else {
                Ok(None)
            }
        }
        crate::server::ReloadWaitStatus::Waiting { pid } => {
            state.last_reload_pid = pid;
            crate::logging::info(&format!(
                "Reconnect wait: pausing reconnect attempts for reload lifecycle event (pid={:?}, state={})",
                pid,
                crate::server::reload_state_summary(RELOAD_MARKER_MAX_AGE)
            ));
            let wait = crate::server::wait_for_reload_handoff_event(pid, &socket_path);
            tokio::pin!(wait);
            let mut redraw = disconnected_redraw_interval(false, state);
            loop {
                tokio::select! {
                    _ = &mut wait => break,
                    _ = redraw.tick() => {
                        terminal.draw(|frame| crate::tui::ui::draw(frame, app))?;
                    }
                    event = event_stream.next() => {
                        if handle_terminal_event_while_disconnected(app, terminal, event)? {
                            return Ok(Some(ConnectOutcome::Quit));
                        }
                    }
                }
            }
            Ok(Some(ConnectOutcome::Retry))
        }
    }
}

pub(super) async fn recover_reloading_server(
    app: &mut App,
    terminal: &mut DefaultTerminal,
    state: &mut RemoteRunState,
    detail: &str,
) -> Result<bool> {
    if crate::tui::is_ssh_remote()
        || state.reload_recovery_attempted
        || crate::server_spawn::is_running().await
    {
        return Ok(false);
    }

    state.reload_recovery_attempted = true;
    state.last_disconnect_reason = Some(detail.to_string());

    let content = reconnect_status_message(app, state, detail);
    if let Some(idx) = state.disconnect_msg_idx {
        let _ = app.replace_display_message_content(idx, content);
    } else {
        app.push_display_message(DisplayMessage::system(content));
        state.disconnect_msg_idx = Some(app.display_messages.len() - 1);
    }
    terminal.draw(|frame| crate::tui::ui::draw(frame, app))?;

    crate::logging::warn(&format!(
        "Reload reconnect failed definitively ({}); spawning a replacement shared server",
        detail
    ));

    match crate::server_spawn::spawn_default_server().await {
        Ok(()) => {
            state.initial_server_start = true;
            state.last_disconnect_reason =
                Some("replacement server started; reconnecting".to_string());
            crate::logging::info("Replacement shared server started after stalled reload");
            Ok(true)
        }
        Err(error) => {
            state.last_disconnect_reason = Some(format!(
                "reload recovery failed while starting server: {}",
                error
            ));
            crate::logging::error(&format!(
                "Failed to start replacement server after reload failure: {}",
                error
            ));
            Ok(false)
        }
    }
}

/// Start a replacement when the server disappeared outside a reload.
///
/// Without this, a client whose daemon crashed or idle-exited (or whose
/// registry/pipe state went stale on Windows) retried forever against nothing
/// (issue #1887). Only spawns when no listener answers on the socket, so a slow
/// but live server is never duplicated.
pub(super) async fn respawn_dead_server(
    app: &mut App,
    terminal: &mut DefaultTerminal,
    state: &mut RemoteRunState,
) -> Result<bool> {
    if crate::server_spawn::BACKGROUND_STARTUP.pending()?
        || !should_respawn_dead_server(state, crate::tui::is_ssh_remote(), Instant::now())
        || reload_handoff_active(state)
        || crate::server_spawn::is_running().await
    {
        return Ok(false);
    }
    state.last_dead_server_respawn = Some(Instant::now());

    let detail = "server is not running; starting a replacement server";
    set_disconnect_status_message(app, state, reconnect_status_message(app, state, detail));
    terminal.draw(|frame| crate::tui::ui::draw(frame, app))?;
    crate::logging::warn(&format!(
        "Reconnect: no live server after {} attempts; spawning a replacement shared server",
        state.reconnect_attempts
    ));

    let socket_path = crate::server::socket_path();
    if crate::server::reap_stale_socket_if_dead(&socket_path).await {
        crate::logging::info("Reconnect: reaped stale socket before respawn");
    }

    match crate::server_spawn::spawn_default_server().await {
        Ok(()) => {
            state.initial_server_start = true;
            state.last_disconnect_reason =
                Some("replacement server started; reconnecting".to_string());
            crate::logging::info("Replacement shared server started after server loss");
            Ok(true)
        }
        Err(error) => {
            state.last_disconnect_reason =
                Some(format!("failed to start a replacement server: {error}"));
            crate::logging::error(&format!(
                "Failed to start replacement server after server loss: {error}"
            ));
            Ok(false)
        }
    }
}
