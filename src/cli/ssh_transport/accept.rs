// Purpose: Accept local clients and give each one an SSH connection.
// Invariants: The number of connections has a limit. A user message may skip one reconnect delay.
// Outbound module/file tree:
// src/cli/ssh_transport/accept.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/ssh_transport.rs
// ├── src/cli/ssh_transport/backoff.rs
// ├── src/cli/ssh_transport/connection.rs
// └── src/cli/ssh_transport/options.rs
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::UnixListener;
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::backoff::{ReconnectBackoff, record_reconnect_failure};
use super::connection::SshConnection;
use super::options::SshOptions;
use super::{MAX_CONNECTIONS, STARTUP_TIMEOUT};

pub(super) async fn accept_connections(
    listener: UnixListener,
    options: SshOptions,
    mut stopped: watch::Receiver<bool>,
    mut initial: Option<SshConnection>,
) {
    let mut connections = JoinSet::new();
    let backoff = Arc::new(Mutex::new(ReconnectBackoff::default()));
    let mut accept_failures = 0u32;
    loop {
        tokio::select! {
            biased;
            _ = stopped.changed() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            accepted = listener.accept() => {
                let stream = match accepted {
                    Ok((stream, _)) => {
                        accept_failures = 0;
                        stream
                    }
                    Err(error) => {
                        // Usually a short lack of file handles. Ending the loop would stop every later reconnect.
                        accept_failures = accept_failures.saturating_add(1);
                        if accept_failures.is_power_of_two() {
                            crate::logging::warn(&format!("Native SSH could not accept a local client (attempt {accept_failures}): {error}"));
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                };
                if connections.len() >= MAX_CONNECTIONS { continue; }
                let user_requested_retry = crate::tui::take_immediate_ssh_reconnect_request();
                if backoff.lock().map(|b| b.should_defer(std::time::Instant::now(), user_requested_retry)).unwrap_or(false) {
                    // Drop the stream: the client sees a closed connection and retries later.
                    continue;
                }
                let backoff = backoff.clone();
                let options = options.clone();
                let mut stopped = stopped.clone();
                let initial = initial.take();
                let deadline = tokio::time::Instant::now() + STARTUP_TIMEOUT;
                connections.spawn(async move {
                    let established = initial.is_some();
                    // OpenSSH borrows a live master or connects directly. Preparing
                    // a replacement here can outlast the TUI's readiness timeout.
                    let mut ssh = match initial.map(Ok).unwrap_or_else(|| options.command().and_then(SshConnection::spawn_process)) {
                        Ok(ssh) => ssh,
                        Err(error) => {
                            let (log, failures) = record_reconnect_failure(&backoff);
                            if log { crate::logging::warn(&format!("Native SSH reconnect failed (attempt {failures}, backing off): {error:#}")); }
                            return;
                        }
                    };
                    let connected = tokio::select! {
                        biased;
                        _ = stopped.changed() => None,
                        connected = async { if established { Ok(()) } else { ssh.establish(deadline).await } } => Some(connected),
                    };
                    if !matches!(connected, Some(Ok(()))) {
                        ssh.shutdown().await;
                        if let Some(Err(error)) = connected {
                            let (log, failures) = record_reconnect_failure(&backoff);
                            if log {
                                crate::logging::warn(&format!("Native SSH reconnect failed (attempt {failures}, backing off): {error:#}; {}", ssh.diagnostic()));
                            }
                        }
                        return;
                    }
                    if let Some(previous) = backoff.lock().ok().and_then(|mut b| b.succeed()) {
                        crate::logging::info(&format!("Native SSH reconnected after {previous} failed attempts"));
                    }
                    let (mut read, mut write) = stream.into_split();
                    let outcome = tokio::select! {
                        biased;
                        _ = stopped.changed() => Ok(0),
                        result = tokio::io::copy(&mut read, &mut ssh.writer) => result,
                        result = tokio::io::copy(&mut ssh.reader, &mut write) => result,
                    };
                    ssh.shutdown().await;
                    if let Err(error) = outcome {
                        crate::logging::warn(&format!("Native SSH stream failed: {error}; {}", ssh.diagnostic()));
                    }
                });
            }
        }
    }
    drop(listener);
    if let Some(mut ssh) = initial.take() {
        ssh.shutdown().await;
    }
    // Guard drop wakes all children, which explicitly kill and reap SSH.
    while connections.join_next().await.is_some() {}
}
