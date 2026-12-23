// Purpose: Track disconnects, display recovery status and decide reload and takeover eligibility.
// Invariants: Throttle replacement attempts and schedule each recovery identity at most once.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_context_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_input.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: ratatui [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/commands_desktop.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/attach.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_context_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/reload.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/held_retry_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/post_connect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/observe_tools.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/connection_header.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/reconnect_takeover.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// └── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
#[path = "reconnect_input.rs"]
mod input;
use super::{App, DisplayMessage, ProcessingStatus, process_remote_followups};
use crate::bus::BusEvent;
use crate::tool::selfdev::ReloadContext;
use crate::tui::app::PendingReloadReconnectStatus;
use crate::tui::backend::{RemoteConnection, RemoteDisconnectReason};
use crate::tui::terminal_events::EventStream;
use anyhow::Result;
use input::disconnected_input;
use ratatui::DefaultTerminal;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tokio::time::MissedTickBehavior;

const RELOAD_MARKER_MAX_AGE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(in crate::tui::app) struct RemoteRunState {
    pub reconnect_attempts: u32,
    pub disconnect_msg_idx: Option<usize>,
    pub disconnect_start: Option<Instant>,
    pub initial_server_start: bool,
    pub last_disconnect_reason: Option<String>,
    pub server_reload_in_progress: bool,
    pub reload_recovery_attempted: bool,
    pub last_reload_pid: Option<u32>,
    /// When this client last tried to start a replacement for a server that
    /// vanished outside a reload. Throttles respawns (issue #1887).
    pub last_dead_server_respawn: Option<Instant>,
}

/// Failed attempts before a client concludes the server is gone, not restarting.
const DEAD_SERVER_RESPAWN_MIN_ATTEMPTS: u32 = 3;
/// Minimum spacing between replacement-server spawns from one client.
const DEAD_SERVER_RESPAWN_INTERVAL: Duration = Duration::from_secs(60);
/// After this long disconnected, redraw much less often. Nothing on screen
/// changes between attempts except spinners, and a large transcript makes each
/// full redraw expensive enough to hold a core when it runs forever (#1887).
const LONG_DISCONNECT_THRESHOLD: Duration = Duration::from_secs(30);
const LONG_DISCONNECT_REDRAW: Duration = Duration::from_secs(5);

pub(in crate::tui::app) fn should_respawn_dead_server(
    state: &RemoteRunState,
    ssh_remote: bool,
    now: Instant,
) -> bool {
    !ssh_remote
        && !state.initial_server_start
        && !state.server_reload_in_progress
        && state.reconnect_attempts >= DEAD_SERVER_RESPAWN_MIN_ATTEMPTS
        && state
            .last_dead_server_respawn
            .is_none_or(|at| now.duration_since(at) >= DEAD_SERVER_RESPAWN_INTERVAL)
}

#[expect(
    clippy::large_enum_variant,
    reason = "connected outcome carries a live RemoteConnection while the small control variants remain simple"
)]
pub(in crate::tui::app) enum ConnectOutcome {
    Connected(RemoteConnection),
    Retry,
    Quit,
}

pub(in crate::tui::app) enum PostConnectOutcome {
    Ready,
    Quit,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::tui::app) struct ReloadReconnectHints {
    pub reload_ctx_for_session: Option<ReloadContext>,
    pub has_client_reload_marker: bool,
}

pub(super) fn format_disconnect_reason(reason: &RemoteDisconnectReason) -> String {
    match reason {
        RemoteDisconnectReason::PeerClosed => "server closed the connection".to_string(),
        RemoteDisconnectReason::Io(err) => {
            let lowered = err.to_lowercase();
            if lowered.contains("connection reset") {
                "connection reset by server".to_string()
            } else if lowered.contains("broken pipe") {
                "broken pipe while talking to server".to_string()
            } else if lowered.contains("timed out") {
                "connection timed out".to_string()
            } else {
                err.clone()
            }
        }
        RemoteDisconnectReason::Protocol(err) => {
            format!("protocol error while reading server event: {}", err)
        }
    }
}

pub(in crate::tui::app) fn should_allow_reconnect_takeover(
    app: &App,
    state: &RemoteRunState,
    session_to_resume: Option<&str>,
) -> bool {
    if state.reconnect_attempts == 0 {
        return false;
    }

    let Some(session_to_resume) = session_to_resume else {
        return false;
    };

    app.remote_session_id
        .as_deref()
        .map(|remote_session_id| remote_session_id == session_to_resume)
        .unwrap_or(false)
}

fn reconnect_details(app: &App, state: &RemoteRunState) -> (String, String) {
    let elapsed = state
        .disconnect_start
        .map(|start| start.elapsed())
        .unwrap_or_default();
    let elapsed_str = if elapsed.as_secs() < 60 {
        format!("{}s", elapsed.as_secs())
    } else {
        format!("{}m {}s", elapsed.as_secs() / 60, elapsed.as_secs() % 60)
    };

    let session_name = app
        .remote_session_id
        .as_ref()
        .and_then(|id| crate::id::extract_session_name(id))
        .or_else(|| {
            app.resume_session_id
                .as_ref()
                .and_then(|id| crate::id::extract_session_name(id))
        });
    let resume_hint = if let Some(host) = crate::tui::ssh_remote_host() {
        let id = app
            .remote_session_id
            .as_deref()
            .or(app.resume_session_id.as_deref())
            .unwrap_or("pending");
        format!(" · SSH {host} · remote session {id}")
    } else if let Some(name) = &session_name {
        format!(" · resume: jcode --resume {}", name)
    } else {
        String::new()
    };

    (elapsed_str, resume_hint)
}

pub(super) fn reconnect_status_message(app: &App, state: &RemoteRunState, detail: &str) -> String {
    let (elapsed_str, resume_hint) = reconnect_details(app, state);
    format!(
        "⚡ Connection lost - retrying (attempt {}, {}) - {}{}",
        state.reconnect_attempts.max(1),
        elapsed_str,
        detail,
        resume_hint,
    )
}

pub(super) fn reload_wait_status_message(
    app: &App,
    state: &RemoteRunState,
    detail: &str,
) -> String {
    let (elapsed_str, resume_hint) = reconnect_details(app, state);
    format!(
        "⚡ Server reload in progress - waiting for handoff ({}) - {}{}",
        elapsed_str, detail, resume_hint,
    )
}

static SERVERLESS_CONNECT_ANNOUNCED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// True while a serverless launch is still making its first connection.
pub(crate) fn serverless_quiet_startup_active() -> bool {
    !SERVERLESS_CONNECT_ANNOUNCED.load(std::sync::atomic::Ordering::Acquire)
        && crate::tui::serverless_runtime_label().is_some()
}

impl App {
    pub(crate) fn set_remote_startup_phase(&mut self, phase: crate::tui::app::RemoteStartupPhase) {
        use crate::tui::app::RemoteStartupPhase;
        // Serverless launches show one steady phase until connected, then a
        // single "connected in Xs" line, instead of a run of state changes.
        let phase = if serverless_quiet_startup_active()
            && !matches!(phase, RemoteStartupPhase::WaitingForReload)
        {
            RemoteStartupPhase::Connecting
        } else {
            phase
        };
        let changed = self.remote_startup_phase.as_ref() != Some(&phase);
        self.remote_startup_phase = Some(phase);
        if changed || self.remote_startup_phase_started.is_none() {
            self.remote_startup_phase_started = Some(Instant::now());
        }
    }
}

/// Replace serverless startup chatter with one line once the session loads.
pub(crate) fn announce_serverless_connected(app: &mut App) {
    if !serverless_quiet_startup_active() {
        return;
    }
    SERVERLESS_CONNECT_ANNOUNCED.store(true, std::sync::atomic::Ordering::Release);
    let secs = app.app_started.elapsed().as_secs_f64();
    let content = if jcode_env::var(crate::serverless_client::SERVERLESS_GRANT_ENV)
        .is_ok_and(|v| !v.trim().is_empty())
    {
        format!("Connected to serverless in {secs:.1}s")
    } else {
        format!("Serverless unreachable, running locally ({secs:.1}s)")
    };
    app.push_display_message(DisplayMessage {
        role: "system".to_string(),
        content,
        tool_calls: Vec::new(),
        duration_secs: None,
        title: None,
        tool_data: None,
    });
}

fn set_disconnect_status_message(app: &mut App, state: &mut RemoteRunState, content: String) {
    if serverless_quiet_startup_active() {
        return;
    }
    if let Some(idx) = state.disconnect_msg_idx {
        let _ = app.replace_display_message_content(idx, content);
    } else {
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content,
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        state.disconnect_msg_idx = Some(app.display_messages.len() - 1);
    }
}

pub(in crate::tui::app) fn disconnected_redraw_period(
    initial_connect: bool,
    disconnected_for: Option<Duration>,
) -> Duration {
    if initial_connect {
        crate::tui::REDRAW_REMOTE_STARTUP
    } else if disconnected_for.is_some_and(|elapsed| elapsed >= LONG_DISCONNECT_THRESHOLD) {
        LONG_DISCONNECT_REDRAW
    } else {
        Duration::from_millis(1000)
    }
}

fn disconnected_redraw_interval(
    initial_connect: bool,
    state: &RemoteRunState,
) -> tokio::time::Interval {
    let period = disconnected_redraw_period(
        initial_connect,
        state.disconnect_start.map(|start| start.elapsed()),
    );
    let mut interval = tokio::time::interval(period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    interval
}

pub(in crate::tui::app) fn reload_handoff_active(state: &RemoteRunState) -> bool {
    !crate::tui::is_ssh_remote()
        && (state.server_reload_in_progress || super::session_persistence::reload_marker_active())
}

pub(in crate::tui::app) fn should_use_same_session_fast_path(
    reconnected_after_disconnect: bool,
    session_to_resume: Option<&str>,
    remote_session_id: Option<&str>,
    has_display_messages: bool,
    reload_reconnect_needs_server_history: bool,
) -> bool {
    reconnected_after_disconnect
        && !reload_reconnect_needs_server_history
        && session_to_resume
            .zip(remote_session_id)
            .map(|(resume_id, remote_id)| resume_id == remote_id)
            .unwrap_or(false)
        && has_display_messages
}

mod attach;
mod connect;
mod recovery;
pub(in crate::tui::app) use attach::handle_post_connect;
pub(in crate::tui::app) use connect::connect_with_retry;
#[cfg(test)]
pub(super) use connect::submitted_during_backoff;
pub(super) fn load_reload_reconnect_hints(
    app: &mut App,
    session_to_resume: Option<&str>,
) -> ReloadReconnectHints {
    if crate::tui::is_ssh_remote()
        || session_to_resume.is_some_and(|id| app.handles_local_recovery(id))
    {
        return ReloadReconnectHints::default();
    }
    let reload_ctx_for_session = session_to_resume.and_then(|sid| {
        let result = ReloadContext::peek_for_session(sid);
        crate::logging::info(&format!(
            "Reload peek_for_session({}) = {:?}",
            sid,
            result.as_ref().map(|r| r.is_some())
        ));
        result.ok().flatten()
    });

    let has_client_reload_marker = session_to_resume
        .and_then(|sid| {
            let jcode_dir = crate::storage::jcode_dir().ok()?;
            let marker = jcode_dir.join(format!("client-reload-pending-{}", sid));
            if marker.exists() {
                let info = std::fs::read_to_string(&marker).ok()?;
                let _ = std::fs::remove_file(&marker);
                crate::logging::info(&format!(
                    "Found client-reload-pending marker for {}, injecting reload info",
                    sid
                ));
                if app.reload_info.is_empty() {
                    for line in info.lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            app.reload_info.push(trimmed.to_string());
                        }
                    }
                }
                Some(())
            } else {
                None
            }
        })
        .is_some();

    ReloadReconnectHints {
        reload_ctx_for_session,
        has_client_reload_marker,
    }
}

/// Reconnect can dispatch before its bootstrap History arrives. Remember a
/// recovery after it leaves the queue, including while its turn is running or
/// finished, instead of treating an empty queue as permission to send it again.
pub(in crate::tui::app) fn queue_reload_continuation_once(
    app: &mut App,
    session_id: &str,
    directive: crate::tool::selfdev::ReloadRecoveryDirective,
    notice: &str,
) -> bool {
    // Initiator notices identify the build even if background-task notes were
    // regenerated between the local context and the server snapshot. Legacy
    // interrupted-peer recovery has no notice and uses its stable prompt.
    let identity = directive
        .reconnect_notice
        .as_ref()
        .unwrap_or(&directive.continuation_message)
        .clone();
    if !app
        .scheduled_reload_recoveries
        .insert((session_id.to_string(), identity))
    {
        crate::logging::info(&format!(
            "RECOVERY_BOOTSTRAP_SUPPRESSED source=tui_reconnect session_id={:?} request_id={:?} reason=already_scheduled scheduled_count={} queued_count={}",
            session_id,
            app.current_message_id,
            app.scheduled_reload_recoveries.len(),
            app.hidden_queued_system_messages.len(),
        ));
        return false;
    }
    let continuation = directive.continuation_message;
    let already_queued = app
        .hidden_queued_system_messages
        .iter()
        .any(|queued| queued == &continuation)
        || app
            .rate_limit_pending_message
            .as_ref()
            .and_then(|pending| pending.system_reminder.as_ref())
            .is_some_and(|queued| queued == &continuation);
    if already_queued {
        crate::logging::info(&format!(
            "RECOVERY_BOOTSTRAP_SUPPRESSED source=tui_reconnect session_id={:?} request_id={:?} reason=already_queued scheduled_count={} queued_count={}",
            session_id,
            app.current_message_id,
            app.scheduled_reload_recoveries.len(),
            app.hidden_queued_system_messages.len(),
        ));
        return false;
    }
    app.push_display_message(DisplayMessage::system(notice));
    app.hidden_queued_system_messages.push(continuation);
    app.reload_recovery_dispatch_pending = true;
    crate::logging::info(&format!(
        "RECOVERY_CONTINUATION_QUEUED source=tui_reconnect session_id={:?} request_id={:?} scheduled_count={} queued_count={}",
        session_id,
        app.current_message_id,
        app.scheduled_reload_recoveries.len(),
        app.hidden_queued_system_messages.len(),
    ));
    true
}

#[cfg(test)]
#[path = "reconnect_context_tests.rs"]
mod reconnect_context_tests;

#[path = "reconnect_helpers_01.rs"]
mod continuation;
pub(in crate::tui::app) use continuation::finalize_reload_reconnect;
