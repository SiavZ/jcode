// Purpose: Attempt the remote connection while servicing redraws and input during backoff.
// Invariants: Keep startup retries responsive and let a new submission shorten disconnected waits.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server_spawn.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/recovery.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [runtime]
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// └── crates/jcode-tui/src/tui/app/remote_tests/korean_input.rs
use super::*;

use super::recovery::{
    recover_reloading_server, respawn_dead_server, wait_for_reload_handoff_before_reconnect,
};
pub(in crate::tui::app) async fn connect_with_retry(
    app: &mut App,
    terminal: &mut DefaultTerminal,
    event_stream: &mut EventStream,
    state: &mut RemoteRunState,
    session_to_resume: Option<&str>,
    remote_working_dir: Option<&str>,
    agent_profile_name: Option<&str>,
) -> Result<ConnectOutcome> {
    crate::server_spawn::BACKGROUND_STARTUP.pending()?;
    if let Some(outcome) =
        wait_for_reload_handoff_before_reconnect(app, terminal, event_stream, state).await?
    {
        return Ok(outcome);
    }

    app.reconnect_claude_cli_login();
    let client_has_local_history = !crate::tui::is_ssh_remote()
        && session_to_resume.is_some()
        && !app.display_messages().is_empty();
    let history_base =
        session_to_resume.and_then(|session_id| app.take_history_base_for_subscribe(session_id));
    let client_instance_id = app.remote_client_instance_id.clone();
    let allow_session_takeover = should_allow_reconnect_takeover(app, state, session_to_resume);
    let connect = RemoteConnection::connect_with_startup_profile(
        session_to_resume,
        Some(client_instance_id.as_str()),
        client_has_local_history,
        history_base,
        allow_session_takeover,
        remote_working_dir,
        agent_profile_name,
        app.pending_startup_accounts.clone(),
    );
    crate::logging::info(&format!(
        "Remote reconnect attempt: resume={:?}, reconnect_attempts={}, client_instance_id={}, local_history={}, allow_takeover={}",
        session_to_resume,
        state.reconnect_attempts,
        client_instance_id,
        client_has_local_history,
        allow_session_takeover,
    ));
    tokio::pin!(connect);
    let mut redraw = disconnected_redraw_interval(state.reconnect_attempts == 0, state);

    match loop {
        tokio::select! {
            result = &mut connect => break result,
            _ = redraw.tick() => {
                terminal.draw(|frame| crate::tui::ui::draw(frame, app))?;
            }
            event = event_stream.next() => {
                if handle_terminal_event_while_disconnected(app, terminal, event)? {
                    return Ok(ConnectOutcome::Quit);
                }
            }
        }
    } {
        Ok(remote) => {
            if app.pending_startup_accounts.take().is_some() {
                let session = remote
                    .session_id()
                    .ok_or_else(|| anyhow::anyhow!("Startup account connection has no session"))?
                    .to_string();
                app.remote_session_id = Some(session.clone());
                app.resume_session_id = Some(session);
            }
            // Request IDs are scoped to a connection. Old acknowledgements cannot
            // arrive on this new socket and must not swallow a new turn's Done.
            app.usage_reset.invalidate_requests.clear();
            app.reset_account_requests_for_new_connection();
            app.reset_swarm_navigation_connection();
            crate::logging::info(&format!(
                "[TIMING] remote bootstrap: connected after {}ms (resume={:?}, reconnect_attempts={})",
                app.app_started.elapsed().as_millis(),
                session_to_resume,
                state.reconnect_attempts
            ));
            if let Some(idx) = state.disconnect_msg_idx.take() {
                let _ = app.remove_display_message(idx);
            }
            state.disconnect_start = None;
            state.last_disconnect_reason = None;
            state.reload_recovery_attempted = false;
            state.last_reload_pid = None;
            state.last_dead_server_respawn = None;
            Ok(ConnectOutcome::Connected(remote))
        }
        Err(e) => {
            if crate::tui::backend::StartupAccounts::is_rejected(&e) {
                return Err(e);
            }
            if state.reconnect_attempts == 0 && !app.server_spawning {
                if let Some(host) = crate::tui::ssh_remote_host() {
                    return Err(anyhow::anyhow!(
                        "Failed to connect to the SSH adapter for {host}: {e}"
                    ));
                }
                return Err(anyhow::anyhow!(
                    "Failed to connect to server. Is `jcode serve` running? Error: {}",
                    e
                ));
            }

            let is_initial_server_start = app.server_spawning && state.reconnect_attempts == 0;
            if app.server_spawning && state.reconnect_attempts == 0 {
                state.initial_server_start = true;
                app.server_spawning = false;
            }
            state.reconnect_attempts += 1;
            state.disconnect_start.get_or_insert_with(Instant::now);

            let msg_content = if is_initial_server_start || state.initial_server_start {
                app.set_remote_startup_phase(crate::tui::app::RemoteStartupPhase::StartingServer);
                "⏳ Starting server...".to_string()
            } else {
                app.set_remote_startup_phase(crate::tui::app::RemoteStartupPhase::Reconnecting {
                    attempt: state.reconnect_attempts,
                });
                let fallback_reason = e.root_cause().to_string();
                reconnect_status_message(
                    app,
                    state,
                    state
                        .last_disconnect_reason
                        .as_deref()
                        .unwrap_or(fallback_reason.as_str()),
                )
            };

            set_disconnect_status_message(app, state, msg_content);
            terminal.draw(|frame| crate::tui::ui::draw(frame, app))?;

            if reload_handoff_active(state) {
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
                            "Reconnect reload handoff: ready immediately (state={})",
                            crate::server::reload_state_summary(RELOAD_MARKER_MAX_AGE)
                        ));
                        return Ok(ConnectOutcome::Retry);
                    }
                    crate::server::ReloadWaitStatus::Failed(detail) => {
                        crate::logging::warn(&format!(
                            "Reconnect reload handoff: failed detail={:?} state={}",
                            detail,
                            crate::server::reload_state_summary(RELOAD_MARKER_MAX_AGE)
                        ));
                        let detail = detail.unwrap_or_else(|| {
                            "reload failed before the replacement server became ready; starting replacement server"
                                .to_string()
                        });
                        if recover_reloading_server(app, terminal, state, &detail).await? {
                            return Ok(ConnectOutcome::Retry);
                        }
                    }
                    crate::server::ReloadWaitStatus::Idle => {
                        crate::logging::warn(&format!(
                            "Reconnect reload handoff: idle without ready server state={}",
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
                            return Ok(ConnectOutcome::Retry);
                        }
                    }
                    crate::server::ReloadWaitStatus::Waiting { pid } => {
                        state.last_reload_pid = pid;
                        crate::logging::info(&format!(
                            "Reconnect wait: awaiting reload lifecycle event (pid={:?}, state={})",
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
                                    if handle_terminal_event_while_disconnected(
                                        app,
                                        terminal,
                                        event,
                                    )? {
                                        return Ok(ConnectOutcome::Quit);
                                    }
                                }
                            }
                        }
                        return Ok(ConnectOutcome::Retry);
                    }
                }
            } else if respawn_dead_server(app, terminal, state).await? {
                return Ok(ConnectOutcome::Retry);
            }

            let startup_pending = crate::server_spawn::BACKGROUND_STARTUP.pending()?;
            let backoff = reconnect_backoff(
                state.initial_server_start,
                state.reconnect_attempts,
                startup_pending,
            );
            if !startup_pending && state.reconnect_attempts > 20 {
                state.initial_server_start = false;
            }
            let sleep = tokio::time::sleep(backoff);
            tokio::pin!(sleep);
            let mut redraw = disconnected_redraw_interval(false, state);
            let queued_before_wait = app.queued_messages.len();
            loop {
                tokio::select! {
                    _ = &mut sleep => break,
                    _ = redraw.tick() => {
                        terminal.draw(|frame| crate::tui::ui::draw(frame, app))?;
                    }
                    event = event_stream.next() => {
                        if handle_terminal_event_while_disconnected(
                            app,
                            terminal,
                            event,
                        )? {
                            return Ok(ConnectOutcome::Quit);
                        }
                        // Enter must wake the retry timer, while ordinary editing,
                        // empty submissions and local commands leave it alone.
                        if submitted_during_backoff(queued_before_wait, app.queued_messages.len()) {
                            break;
                        }
                    }
                }
            }

            Ok(ConnectOutcome::Retry)
        }
    }
}

// A slow but bounded cloud bootstrap is not a lost connection. Keep probing
// promptly until it completes instead of backing off for 30 seconds just as
// its socket becomes ready.
fn reconnect_backoff(initial_start: bool, attempts: u32, startup_pending: bool) -> Duration {
    if startup_pending || (initial_start && attempts <= 20) || attempts <= 2 {
        Duration::from_millis(100)
    } else {
        Duration::from_secs((1u64 << (attempts - 2).min(5)).min(30))
    }
}

pub(in crate::tui::app::remote) fn submitted_during_backoff(before: usize, after: usize) -> bool {
    after > before
}

#[cfg(test)]
mod startup_backoff_tests {
    use super::*;

    #[test]
    fn slow_cloud_bootstrap_never_enters_disconnect_backoff() {
        for attempts in [0, 2, 20, 21, 22, 100, u32::MAX] {
            assert_eq!(
                reconnect_backoff(true, attempts, true),
                Duration::from_millis(100)
            );
        }
    }

    #[test]
    fn ordinary_disconnects_keep_exponential_backoff() {
        assert_eq!(
            reconnect_backoff(false, 2, false),
            Duration::from_millis(100)
        );
        assert_eq!(reconnect_backoff(false, 3, false), Duration::from_secs(2));
        assert_eq!(
            reconnect_backoff(true, 20, false),
            Duration::from_millis(100)
        );
        assert_eq!(reconnect_backoff(true, 22, false), Duration::from_secs(30));
    }
}
