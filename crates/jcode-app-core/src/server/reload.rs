// Purpose: Receive and acknowledge reload signals, drain work and replace the daemon with the chosen binary.
// Invariants: Preserve provider launch flags, fence hosted work and publish a failure when replacement cannot proceed.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/reload_exec_target.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_snapshots.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/reload_tests.rs
// ├── crates/jcode-app-core/src/server/reload_trace.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_session/reload_request.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_target_attach_tests.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// └── crates/jcode-app-core/src/server/reload_tests.rs
use crate::server::reload_recovery::ReloadRecoveryRole;
use crate::server::{SwarmEvent, SwarmEventType, SwarmMember};
use crate::tool::selfdev::ReloadContext;
use jcode_agent_runtime::InterruptSignal;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{RwLock, broadcast, watch};

use super::SessionAgents;

const RELOAD_GRACEFUL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) fn hosted_daemon() -> bool {
    jcode_env::var(crate::serverless_client::SERVERLESS_RUNTIME_ENV)
        .is_ok_and(|value| !value.trim().is_empty())
}

/// History and Reload each hold one request reservation. Background workers
/// can outlive their turns. This is a hint only: a peer can start work before
/// the listener reserves idle below.
pub(super) fn hosted_reload_busy() -> bool {
    hosted_daemon()
        && (!crate::turn_cancel_registry::active_session_ids().is_empty()
            || crate::runtime_activity::global().has_other_activity())
}

/// A hosted stream is a relay, not the owner of the turn. Interrupting it
/// drops the worker while the old gateway can still hold the session lease.
/// Don't queue a writer behind an active turn: nested tool calls and Stop
/// must still be admitted. Hold the idle reservation all the way to exec.
async fn wait_for_hosted_idle(
    gate: &crate::runtime_activity::ActivityGate,
) -> tokio::sync::OwnedRwLockWriteGuard<()> {
    loop {
        if let Some(idle) = gate.try_idle() {
            return idle;
        }
        // A release can race the notification subscription, and the last
        // reader can still hold its runtime lock when it notifies waiters.
        tokio::select! {
            () = gate.changed() => {},
            () = tokio::time::sleep(Duration::from_secs(1)) => {},
        }
    }
}

fn prepare_server_exec(cmd: &mut std::process::Command, socket_path: &std::path::Path) {
    // The replacement daemon must own the published socket paths. Unlink them
    // before exec so we never inherit a stale on-disk endpoint through reload.
    crate::server::cleanup_socket_pair(socket_path);
    cmd.env_remove("JCODE_READY_FD");

    // The shared daemon may have inherited stderr from the client process that
    // originally spawned it. Once that client exits, later reload execs can hit
    // SIGPIPE during boot when they emit provider/model notices to stderr,
    // killing the replacement server before it binds the socket. The daemon
    // logs to the file logger, so detach stdio for exec-based reloads.
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
}

/// Global flags the daemon was launched with that select its provider. The
/// replacement must serve the same provider (managed cloud hosts start with
/// `--provider jcode` when they have no model login of their own).
fn inherited_serve_flags(args: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut args = args.into_iter().skip(1);
    while let Some(arg) = args.next() {
        if arg == "serve" {
            break;
        }
        match arg.as_str() {
            "-p" | "--provider" | "-m" | "--model" => {
                if let Some(value) = args.next() {
                    out.push(arg);
                    out.push(value);
                }
            }
            _ if arg.starts_with("--provider=") || arg.starts_with("--model=") => out.push(arg),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod inherited_serve_flags_tests {
    use super::inherited_serve_flags;
    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn keeps_provider_and_model_before_serve_only() {
        assert_eq!(
            inherited_serve_flags(args(&[
                "jcode",
                "--provider",
                "jcode",
                "serve",
                "--socket",
                "/x"
            ])),
            args(&["--provider", "jcode"])
        );
        assert_eq!(
            inherited_serve_flags(args(&[
                "jcode",
                "--no-update",
                "--model=x",
                "serve",
                "--provider",
                "y"
            ])),
            args(&["--model=x"])
        );
        assert!(inherited_serve_flags(args(&["jcode", "serve"])).is_empty());
    }
}

async fn receive_reload_signal(
    rx: &mut watch::Receiver<Option<crate::server::ReloadSignal>>,
    last_request_id: &mut Option<String>,
) -> Option<crate::server::ReloadSignal> {
    // The reload watch channel keeps holding the last `Some(signal)` after it is
    // sent (it is never reset to `None`), so `borrow_and_update` would keep
    // handing back the same signal on every loop iteration. In production the
    // caller exec()s/exits after the first one, but a test-session listener just
    // `continue`s -- which previously turned into a hot busy-loop that starved
    // the runtime (single-threaded #[tokio::test]) and hung the reload e2e tests.
    // Dedupe by request_id so each distinct signal is delivered exactly once.
    loop {
        if let Some(signal) = rx.borrow_and_update().clone()
            && last_request_id.as_deref() != Some(signal.request_id.as_str())
        {
            *last_request_id = Some(signal.request_id.clone());
            return Some(signal);
        }

        if rx.changed().await.is_err() {
            return None;
        }
    }
}

pub(super) async fn await_reload_signal(
    sessions: crate::server::SessionAgents,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    shutdown_signals: Arc<RwLock<HashMap<String, InterruptSignal>>>,
    swarm_event_tx: broadcast::Sender<SwarmEvent>,
) {
    use std::process::Command as ProcessCommand;

    let mut rx = super::reload_state::reload_signal().1.clone();
    // Treat any signal already sitting in the (process-global) reload channel as
    // already handled: a server should only react to reload signals issued after
    // it started listening, never to a stale one left over from a previous run.
    // Without this, in-process e2e servers (which share the global channel) would
    // each immediately re-process the last test's reload signal on startup.
    let mut last_request_id: Option<String> = rx
        .borrow_and_update()
        .as_ref()
        .map(|signal| signal.request_id.clone());

    loop {
        let signal = match receive_reload_signal(&mut rx, &mut last_request_id).await {
            Some(signal) => signal,
            None => return,
        };

        crate::logging::info(&format!(
            "Server: reload signal received via channel request={} hash={} triggering_session={:?} prefer_selfdev_binary={}",
            signal.request_id, signal.hash, signal.triggering_session, signal.prefer_selfdev_binary
        ));
        super::reload_trace::record_value(
            &signal.request_id,
            "signal_received",
            serde_json::json!({
                "hash": signal.hash,
                "triggering_session": signal.triggering_session,
                "prefer_selfdev_binary": signal.prefer_selfdev_binary,
            }),
        );
        let hosted_idle = if hosted_daemon() {
            Some(wait_for_hosted_idle(crate::runtime_activity::global()).await)
        } else {
            None
        };
        let reload_started = std::time::Instant::now();
        let (binary, label) =
            match super::startable_reload_target(signal.prefer_selfdev_binary).await {
                Ok(target) => target,
                Err(refusal) => {
                    crate::server::write_reload_state(
                        &signal.request_id,
                        &signal.hash,
                        crate::server::ReloadPhase::Failed,
                        Some(refusal.clone()),
                    );
                    super::acknowledge_reload_signal(&signal);
                    super::client_session::notify_live_clients(
                        &swarm_members,
                        super::client_session::reload_refused(refusal),
                    )
                    .await;
                    continue;
                }
            };
        crate::server::write_reload_state(
            &signal.request_id,
            &signal.hash,
            crate::server::ReloadPhase::Starting,
            signal.triggering_session.clone(),
        );
        super::acknowledge_reload_signal(&signal);
        if hosted_idle.is_some() {
            super::client_session::notify_live_clients(
                &swarm_members,
                crate::protocol::ServerEvent::Reloading { new_socket: None },
            )
            .await;
        }

        if jcode_env::var("JCODE_TEST_SESSION")
            .map(|value| {
                let trimmed = value.trim();
                !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
            })
            .unwrap_or(false)
        {
            crate::logging::info(
                "Server: JCODE_TEST_SESSION set, skipping process exec for reload test",
            );
            continue;
        }

        persist_reload_recovery_intents(
            &signal.request_id,
            &swarm_members,
            signal.triggering_session.as_deref(),
            hosted_idle.is_none(),
        )
        .await;
        super::reload_trace::record_value(
            &signal.request_id,
            "intent_persistence_complete",
            serde_json::json!({}),
        );

        if hosted_idle.is_none() {
            graceful_shutdown_sessions(
                &signal.request_id,
                &sessions,
                &swarm_members,
                &shutdown_signals,
                &swarm_event_tx,
                signal.triggering_session.as_deref(),
            )
            .await;
        }
        persist_unpersisted_live_sessions(&signal.request_id, &sessions).await;
        crate::logging::info(&format!(
            "Server: graceful shutdown completed for reload request={} after {}ms state={}",
            signal.request_id,
            reload_started.elapsed().as_millis(),
            crate::server::reload_state_summary(std::time::Duration::from_secs(60))
        ));
        super::reload_trace::record_value(
            &signal.request_id,
            "graceful_shutdown_complete",
            serde_json::json!({
                "elapsed_ms": reload_started.elapsed().as_millis(),
                "state": crate::server::reload_state_summary(std::time::Duration::from_secs(60)),
            }),
        );

        // Finalize in-process background tasks (selfdev builds/tests, bash
        // tasks, run_plan drivers) before exec replaces this process image.
        // exec runs no destructors, so without this the task futures vanish:
        // kill_on_drop build children leak, and their status files read
        // Running until the next process's orphan sweep. Aborting here kills
        // the children and persists a deterministic Failed(interrupted by
        // reload) status the agent sees immediately after reload.
        let aborted = crate::background::global()
            .abort_live_tasks_for_reload()
            .await;
        if aborted > 0 {
            crate::logging::info(&format!(
                "Server: finalized {} in-process background task(s) before reload exec",
                aborted
            ));
        }
        super::reload_trace::record_value(
            &signal.request_id,
            "background_tasks_finalized",
            serde_json::json!({ "count": aborted }),
        );

        // exec skips kill_on_drop, and a provider agent that is mid-turn
        // ignores its closed stdin: it would keep acting for the session next
        // to the child the new image starts. Stop them all here.
        let stopped = jcode_base::inherited_children::stop_registered_children_before_exec(
            std::time::Duration::from_secs(2),
        );
        if stopped > 0 {
            crate::logging::info(&format!(
                "Server: stopped {stopped} provider child process(es) before reload exec"
            ));
        }
        super::reload_trace::record_value(
            &signal.request_id,
            "provider_children_stopped",
            serde_json::json!({ "count": stopped }),
        );

        if binary.exists() {
            let socket = super::socket_path();
            crate::logging::info(&format!(
                "Server: exec'ing into {} binary {:?} (socket: {:?}, prep={}ms, state={})",
                label,
                binary,
                socket,
                reload_started.elapsed().as_millis(),
                crate::server::reload_state_summary(std::time::Duration::from_secs(60))
            ));
            super::reload_trace::record_value(
                &signal.request_id,
                "exec_start",
                serde_json::json!({
                    "binary_label": label,
                    "binary": binary,
                    "socket": socket,
                    "elapsed_ms": reload_started.elapsed().as_millis(),
                }),
            );
            let mut cmd = ProcessCommand::new(&binary);
            if label == "managed-cloud" {
                cmd.args(inherited_serve_flags(std::env::args()));
            }
            super::lifecycle::append_reexec_serve_args(&mut cmd, &socket);
            // Auto provider detection is dominated by credential-file probes.
            // The replacement process is the same trusted daemon with the same
            // environment, so carry the already-resolved, non-secret status
            // snapshot across exec instead of repeating those probes while the
            // socket is unavailable. Provider credentials themselves are still
            // loaded normally when their runtimes are constructed or used.
            if let Ok(auth_status) = serde_json::to_string(&crate::auth::AuthStatus::check_fast()) {
                cmd.env("JCODE_RELOAD_AUTH_STATUS", auth_status);
            }
            prepare_server_exec(&mut cmd, &socket);
            let err = crate::platform::replace_process(&mut cmd);
            crate::server::write_reload_state(
                &signal.request_id,
                &signal.hash,
                crate::server::ReloadPhase::Failed,
                Some(err.to_string()),
            );
            crate::logging::error(&format!(
                "Failed to exec into {} {:?}: {}",
                label, binary, err
            ));
        } else {
            crate::server::write_reload_state(
                &signal.request_id,
                &signal.hash,
                crate::server::ReloadPhase::Failed,
                Some(format!("missing binary: {}", binary.display())),
            );
        }
        std::process::exit(42);
    }
}

#[path = "reload_snapshots.rs"]
mod snapshots;
use snapshots::persist_reload_recovery_intents;
pub(super) use snapshots::persist_unpersisted_live_sessions;

#[path = "reload_shutdown.rs"]
mod shutdown;
pub(super) use shutdown::graceful_shutdown_sessions;
#[cfg(test)]
use shutdown::graceful_shutdown_sessions_with_timeout;
#[cfg(test)]
#[path = "reload_tests.rs"]
mod reload_tests;
