// Purpose: Relay SSH bytes to the machine and store its host keys.
// Invariants: Host keys are validated before they are written. The relay ends when its parent SSH process ends.
// Outbound module/file tree:
// src/cli/cloud_managed/proxy.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_managed.rs
// ├── src/cli/cloud_managed/connect.rs
// ├── src/cli/cloud_managed/control_api.rs
// └── src/cli/cloud_managed/ssh_config.rs
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::time::Duration;

use super::connect::connect_unless;
use super::control_api::{Reply, off_runtime};
use super::ssh_config::known_hosts_path;
use super::{HOST, write_private};

pub(super) fn validated_host_keys(reply: &Reply) -> Result<Vec<String>> {
    let keys: Vec<String> = reply
        .host_keys
        .iter()
        .filter(|key| {
            let mut parts = key.split(' ');
            matches!(
                (parts.next(), parts.next(), parts.next()),
                (Some("ssh-ed25519" | "ecdsa-sha2-nistp256"), Some(blob), None)
                    if blob.len() <= 1024 && blob.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
            )
        })
        .cloned()
        .collect();
    if keys.is_empty() {
        bail!("Jcode Cloud did not provide verified host keys");
    }
    Ok(keys)
}

/// `jcode cloud proxy`: SSH `ProxyCommand`. Authorizes this connection, pins
/// host keys, then relays stdin/stdout to the machine's SSH port. Diagnostics
/// go to stderr only, since stdout is the SSH wire.
pub(crate) fn run_proxy() -> Result<()> {
    let abandoned = ssh_parent_watch();
    let reply = connect_unless(
        &mut |message| eprintln!("[jcode cloud] {message}"),
        &abandoned,
    )?;
    relay_proxy(&reply, HOST, &known_hosts_path()?)
}

/// Reports whether the `ssh` that started this proxy has gone away.
///
/// When a caller times out and kills its `ssh`, the proxy is reparented and,
/// without this, keeps polling the API for the rest of the provision deadline
/// on behalf of nobody. On Linux the kernel also delivers SIGTERM the moment
/// the parent dies, which covers the relay phase where nothing polls.
pub(super) fn ssh_parent_watch() -> impl Fn() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: getppid has no preconditions and cannot fail.
        let parent = jcode_sys::getppid();
        #[cfg(target_os = "linux")]
        if let Err(error) = jcode_sys::set_parent_death_signal(libc::SIGTERM) {
            crate::logging::warn(&format!(
                "Cannot watch for SSH parent termination during relay: {error}"
            ));
        }
        // Also catches a parent that died before the prctl.
        move || jcode_sys::getppid() != parent
    }
    #[cfg(not(unix))]
    {
        || false
    }
}

pub(in crate::cli) fn relay_proxy(
    reply: &Reply,
    host: &str,
    known_hosts: &std::path::Path,
) -> Result<()> {
    let address: std::net::IpAddr = reply
        .address
        .as_deref()
        .and_then(|a| a.parse().ok())
        .context("Jcode Cloud returned an invalid host address")?;
    let keys = validated_host_keys(reply)?;
    let known: String = keys.iter().map(|k| format!("{host} {k}\n")).collect();
    write_private(known_hosts, &known)?;
    let addr = std::net::SocketAddr::new(address, reply.port.unwrap_or(22));
    let stream =
        off_runtime(|| std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(20)))
            .with_context(|| format!("connect to the Jcode Cloud machine at {addr}"))?;
    stream.set_nodelay(true).ok();
    let mut upstream_read = stream.try_clone()?;
    let mut upstream_write = stream;
    // Relay raw bytes with no buffering: std's stdout is line-buffered, which
    // would hold SSH's binary packets until a newline happens to appear.
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin();
        let mut buf = [0u8; 32 * 1024];
        loop {
            match std::io::Read::read(&mut stdin, &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if upstream_write.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = upstream_write.shutdown(std::net::Shutdown::Write);
    });
    let mut stdout = raw_stdout()?;
    let mut buf = [0u8; 32 * 1024];
    loop {
        match std::io::Read::read(&mut upstream_read, &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if stdout.write_all(&buf[..n]).is_err() || stdout.flush().is_err() {
                    break;
                }
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn raw_stdout() -> std::io::Result<std::fs::File> {
    jcode_sys::dup_stdout()
}

#[cfg(not(unix))]
fn raw_stdout() -> std::io::Result<std::io::Stdout> {
    Ok(std::io::stdout())
}
