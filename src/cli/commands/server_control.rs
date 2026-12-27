// Purpose: Promote a build and reload or stop the shared server.
// Invariants: Stop without force changes nothing. Reload leaves a server that already runs the newest binary alone.
// Outbound module/file tree:
// src/cli/commands/server_control.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/registry.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── src/cli/commands.rs
use anyhow::Result;
use serde::Serialize;
use std::io::Write;

use super::unwrap_turn_event;

/// Explicitly pin the daemon's shared-server channel to an installed build.
/// Promotion and reload intentionally remain separate operations: updates may
/// advance a shared server that tracks stable, but must not overwrite a build
/// the user deliberately promoted here.
pub fn run_server_promote_command(version: Option<&str>, emit_json: bool) -> Result<()> {
    #[derive(Serialize)]
    struct ServerPromoteReport {
        version: String,
        previous: Option<String>,
        binary: String,
        promoted: bool,
        detail: String,
    }

    let version = match version {
        Some(version) => version.to_string(),
        None => crate::build::read_current_version()?.ok_or_else(|| {
            anyhow::anyhow!("No current version is installed; pass an installed VERSION explicitly")
        })?,
    };
    let previous = crate::build::promote_version_to_shared_server(&version)?;
    let binary = crate::build::version_binary_path(&version)?;
    let promoted = previous.as_deref() != Some(version.as_str());
    let detail = if promoted {
        format!(
            "shared-server channel {} -> {}. Run `jcode server reload` to apply it to the running daemon.",
            previous.as_deref().unwrap_or("<unset>"),
            version
        )
    } else {
        format!(
            "shared-server channel already points to {}. Run `jcode server reload` if the running daemon has not applied it.",
            version
        )
    };
    let report = ServerPromoteReport {
        version,
        previous,
        binary: binary.display().to_string(),
        promoted,
        detail,
    };

    if emit_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("{}", report.detail);
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub(super) struct ServerReloadReport {
    pub(super) socket: String,
    pub(super) had_listener: bool,
    pub(super) forced: bool,
    pub(super) reloaded: bool,
    pub(super) already_current: bool,
    pub(super) handoff_ready: bool,
    pub(super) detail: String,
}

pub(super) fn validate_server_reload_report(report: &ServerReloadReport) -> Result<()> {
    // A reload that asked the old server to hand over, and then never saw the
    // new one take the socket, did not succeed. It is the one outcome a caller
    // cannot infer from the exit status alone: until now every path here
    // returned Ok(()), and the distinction lived only inside the JSON body.
    //
    // Scope is deliberately narrow, because the comment below documents that
    // an installer may call `jcode server reload` unconditionally. The two
    // states that are arguably a success keep exit 0: there was nothing
    // running (`had_listener == false`), or the binary was already current
    // (`already_current`). Only the not-ready handoff, where the daemon is
    // genuinely not serving yet, reports failure.
    // A queued hosted reload has not begun handoff. Its old daemon remains
    // usable and the report must not claim a new binary is already serving.
    if report.reloaded && !report.handoff_ready {
        anyhow::bail!(
            "jcode server reload was requested but the new server never became ready: {}",
            report.detail
        );
    }
    Ok(())
}

/// Gracefully reload the running background server onto the newest binary.
///
/// This is the preferred upgrade path (issue #291): instead of killing the
/// daemon and dropping live headless/swarm sessions, we ask it to hand its
/// sessions off to a freshly exec'd server (the same path `/reload` uses).
///
/// Behavior:
/// - With `force == false` (the default), the server only reloads when it is
///   provably running older code than an available reload candidate. A server
///   already on the newest binary reports "already up to date" and does
///   nothing, which keeps an installer from downgrading a newer/dev daemon or
///   re-entering the reload-loop family (#277).
/// - `force` bypasses the version check. A serverless daemon still waits
///   for active work to finish before dropping its gateway connections.
/// - If no server is running, this is a successful no-op so installers can call
///   it unconditionally.
pub async fn run_server_reload_command(force: bool, emit_json: bool) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    run_server_reload_command_to(force, emit_json, &mut stdout).await
}

pub(super) async fn run_server_reload_command_to(
    force: bool,
    emit_json: bool,
    stdout: &mut impl Write,
) -> Result<()> {
    use crate::protocol::ServerEvent;
    use std::time::Duration;

    let socket = crate::server::socket_path();

    let mut emit = |report: ServerReloadReport| -> Result<()> {
        let outcome = validate_server_reload_report(&report);
        if emit_json {
            serde_json::to_writer_pretty(&mut *stdout, &report)?;
            stdout.write_all(b"\n")?;
        } else if !report.detail.is_empty() {
            writeln!(stdout, "{}", report.detail)?;
        }
        // Keep printing the report above the status check so --json output is
        // byte-identical for callers that parse it.
        outcome
    };

    // No server? Nothing to reload. This is a success so an installer can call
    // `jcode server reload` unconditionally after swapping the binary.
    if !crate::server::has_live_listener(&socket).await {
        // Reap a stale socket left by a crashed daemon so the next launch binds
        // cleanly instead of wedging in a connect-retry loop.
        let reaped = crate::server::reap_stale_socket_if_dead(&socket).await;
        let detail = if reaped {
            "No running jcode server found; cleared a stale socket.".to_string()
        } else {
            "No running jcode server found; nothing to reload.".to_string()
        };
        return emit(ServerReloadReport {
            socket: socket.display().to_string(),
            had_listener: false,
            forced: force,
            reloaded: false,
            already_current: false,
            handoff_ready: false,
            detail,
        });
    }

    let mut client = crate::server::Client::connect().await?;

    // The server requires `Subscribe` as the first frame and rejects any other
    // opening request with "Client must Subscribe with a working_dir before
    // sending stateful requests", so `reload` alone always failed (issue #648).
    // `subscribe()` defaults `working_dir` to the current directory.
    client.subscribe().await?;

    // Before asking the (possibly older) daemon to reload, repair a stale
    // `shared-server` channel from the client side. The running server resolves
    // its reload target from that channel; if it still points at the server's
    // own old binary (the "current client, stale server" state, e.g. after a
    // no-op `/update`), a forced reload would just re-exec the same old binary.
    // Repointing shared-server -> stable when stable is strictly newer gives the
    // reload a newer binary to exec into. Never downgrades; preserves a fresher
    // self-dev pin. Best-effort: a failure here must not block the reload.
    match crate::build::repair_stale_shared_server_channel() {
        Ok(crate::build::SharedServerRepair::Repaired {
            repaired_to,
            previous,
        }) => {
            crate::logging::info(&format!(
                "server reload: repaired stale shared-server channel {:?} -> {} before reload",
                previous, repaired_to
            ));
        }
        Ok(crate::build::SharedServerRepair::AlreadyCurrent) => {}
        Err(err) => {
            crate::logging::warn(&format!(
                "server reload: shared-server channel repair failed (continuing): {}",
                err
            ));
        }
    }

    let request_id = client.reload_with_force(force).await?;

    let mut reloading = false;
    let mut skipped = false;

    // Drive the request to a terminal state. On a real reload the old server
    // exec's a new process, which drops this connection after it sends Done;
    // we treat a disconnect after observing Reloading as the expected handoff.
    loop {
        match client.read_event().await.map(unwrap_turn_event) {
            Ok(ServerEvent::Ack { id }) if id == request_id => {}
            Ok(ServerEvent::Reloading { .. }) => {
                reloading = true;
            }
            Ok(ServerEvent::ReloadProgress { step, .. }) if step == "skip" => {
                skipped = true;
            }
            Ok(ServerEvent::ReloadProgress { step, message, .. }) if step == "deferred" => {
                return emit(ServerReloadReport {
                    socket: socket.display().to_string(),
                    had_listener: true,
                    forced: force,
                    reloaded: false,
                    already_current: false,
                    handoff_ready: false,
                    detail: message,
                });
            }
            Ok(ServerEvent::ReloadProgress {
                message,
                success: Some(false),
                ..
            }) => anyhow::bail!("server reload failed: {message}"),
            Ok(ServerEvent::ReloadProgress { .. }) => {}
            Ok(ServerEvent::Done { id }) if id == request_id => break,
            Ok(ServerEvent::Error { id, message, .. }) if id == request_id => {
                anyhow::bail!("server reload failed: {message}");
            }
            Ok(_) => {}
            Err(e) => {
                // A disconnect mid-reload is the expected handoff; otherwise it
                // is a genuine failure.
                if reloading {
                    break;
                }
                return Err(e);
            }
        }
    }

    if skipped && !reloading {
        return emit(ServerReloadReport {
            socket: socket.display().to_string(),
            had_listener: true,
            forced: force,
            reloaded: false,
            already_current: true,
            handoff_ready: true,
            detail: "jcode server is already running the newest binary; no reload needed."
                .to_string(),
        });
    }

    // Wait (bounded) for the freshly exec'd server to take over the socket so
    // callers know the upgrade actually landed.
    let handoff_ready = matches!(
        crate::server::await_reload_handoff(&socket, Duration::from_secs(30)).await,
        crate::server::ReloadWaitStatus::Ready
    );

    let detail = if handoff_ready {
        "jcode server reloaded onto the newest binary.".to_string()
    } else {
        "jcode server reload requested; the new server is still coming up.".to_string()
    };

    emit(ServerReloadReport {
        socket: socket.display().to_string(),
        had_listener: true,
        forced: force,
        reloaded: true,
        already_current: false,
        handoff_ready,
        detail,
    })
}

/// Stop the running background server gracefully and clear its socket.
///
/// Intended for use after an upgrade so the next launch starts the freshly
/// installed binary instead of a surviving daemon running old code (issue #291).
///
/// Steps:
/// 1. Look up the daemon owning the active socket in the server registry and
///    send it SIGTERM (the daemon has a graceful SIGTERM handler).
/// 2. Wait for the listener to go away (bounded), escalating to SIGKILL only if
///    the process refuses to exit.
/// 3. Reap any leftover stale socket so a later launch binds cleanly.
pub async fn run_server_stop_command(force: bool, emit_json: bool) -> Result<()> {
    use std::time::{Duration, Instant};

    if !force {
        let msg = "`jcode server stop` terminates the daemon and drops any live headless/swarm sessions. \
Prefer `jcode server reload` to pick up an upgrade gracefully. \
Re-run with `--force` if you really want to stop the server.";
        if emit_json {
            println!(
                "{}",
                serde_json::json!({
                    "stopped": false,
                    "force_required": true,
                    "detail": msg,
                })
            );
        }
        anyhow::bail!("{msg}");
    }

    let socket = crate::server::socket_path();
    let had_listener = crate::server::has_live_listener(&socket).await;
    let server_info = crate::registry::find_server_by_socket_sync(&socket);

    #[derive(Serialize)]
    struct ServerStopReport {
        socket: String,
        had_listener: bool,
        signaled_pid: Option<u32>,
        stopped: bool,
        reaped_socket: bool,
        detail: String,
    }

    let mut signaled_pid: Option<u32> = None;
    let mut stopped = false;
    let detail: String;

    if let Some(info) = server_info.as_ref() {
        let pid = info.pid;
        if crate::platform::is_process_running(pid) {
            #[cfg(unix)]
            {
                // The daemon spawns detached with setsid(), so it leads its own
                // process group. Signal the group so any helper children exit too.
                match crate::platform::signal_detached_process_group(pid, libc::SIGTERM) {
                    Ok(()) => {
                        signaled_pid = Some(pid);
                        detail = format!("Sent SIGTERM to jcode server (pid {pid}).");
                    }
                    Err(e) => {
                        detail = format!("Failed to signal jcode server (pid {pid}): {e}");
                    }
                }
            }
            #[cfg(not(unix))]
            {
                match crate::platform::signal_detached_process_group(pid, 0) {
                    Ok(()) => {
                        signaled_pid = Some(pid);
                        detail = format!("Terminated jcode server (pid {pid}).");
                    }
                    Err(e) => {
                        detail = format!("Failed to terminate jcode server (pid {pid}): {e}");
                    }
                }
            }
        } else {
            detail = format!("Registered jcode server (pid {pid}) is not running.");
        }
    } else if had_listener {
        // A listener answers but no registry entry maps to it. We deliberately
        // do not guess a pid; just reap the socket below once the listener is
        // gone. (This is rare: a daemon that bound the socket but never wrote a
        // registry entry.)
        detail = "Found a live server socket with no registry entry.".to_string();
    } else {
        detail = "No running jcode server found.".to_string();
    }

    // Wait for the listener to disappear after signalling. Escalate to SIGKILL
    // once if the daemon does not exit within the graceful window.
    if signaled_pid.is_some() || had_listener {
        let deadline = Instant::now() + Duration::from_secs(5);
        #[cfg(unix)]
        let mut escalated = false;
        loop {
            let listener_gone = !crate::server::has_live_listener(&socket).await;
            let process_gone = signaled_pid
                .map(|pid| !crate::platform::is_process_running(pid))
                .unwrap_or(true);
            if listener_gone && process_gone {
                stopped = true;
                break;
            }
            if Instant::now() >= deadline {
                break;
            }
            #[cfg(unix)]
            if !escalated
                && Instant::now() + Duration::from_secs(2) >= deadline
                && let Some(pid) = signaled_pid
                && crate::platform::is_process_running(pid)
            {
                let _ = crate::platform::signal_detached_process_group(pid, libc::SIGKILL);
                escalated = true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    } else {
        stopped = true;
    }

    // Reap any stale socket the (now-dead) daemon left behind so the next launch
    // binds cleanly instead of wedging in a connect-retry loop.
    let reaped = crate::server::reap_stale_socket_if_dead(&socket).await;

    if emit_json {
        let report = ServerStopReport {
            socket: socket.display().to_string(),
            had_listener,
            signaled_pid,
            stopped,
            reaped_socket: reaped,
            detail: detail.clone(),
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        if !detail.is_empty() {
            println!("{detail}");
        }
        if stopped && signaled_pid.is_some() {
            println!("jcode server stopped.");
        }
        if reaped {
            println!("Cleared a stale jcode socket.");
        }
    }

    // Nothing running counts as stopped, so an installer can call this unconditionally.
    anyhow::ensure!(
        stopped,
        "jcode server did not exit cleanly; it may still be shutting down. Re-run if needed."
    );
    Ok(())
}
