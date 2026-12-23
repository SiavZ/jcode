// Purpose: Connect a launch to its serverless runtime through a tunnel or an owned server.
// Invariants: API bridges and headless runs wait for the grant. Only an interactive launch may fall back to a local runtime.
// Outbound module/file tree:
// src/cli/dispatch/serverless_launch.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server_spawn.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/startup_profile.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/args.rs
// ├── src/cli/dispatch.rs
// └── src/cli/dispatch/server_lifecycle.rs
use anyhow::{Context, Result};

use super::optional_env;
use super::server_lifecycle::{await_serverless_startup, spawn_owned_server_with_announce};
use crate::cli::args::{Args, Command};
use crate::server;

/// How long an interactive launch waits on the gateway before falling back to
/// a local runtime. Kept well under the overall startup timeout.
const SERVERLESS_EXCHANGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Set when a `--serverless` launch is starting its owned server in the
/// background, so client startup neither waits for nor spawns a daemon.
pub(super) static SERVERLESS_SERVER_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(super) fn serverless_default_enabled() -> bool {
    match optional_env("JCODE_SERVERLESS") {
        Some(v) => !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off" | ""
        ),
        None => crate::config::Config::load()
            .features
            .serverless
            .unwrap_or(false),
    }
}

/// Point the client at its serverless runtime: an SSH tunnel when a host was
/// given, otherwise a server owned by this run and booted with a grant.
pub(super) async fn start_serverless_runtime(args: &mut Args) -> Result<()> {
    let headless_serverless_run =
        args.serverless && matches!(&args.command, Some(Command::Run { .. }));
    if args.serverless && (args.socket.is_none() || headless_serverless_run) {
        if !headless_serverless_run && let Some(ssh_host) = args.serverless_host.as_deref() {
            let sock = ensure_serverless_runtime_tunnel(Some(ssh_host))?;
            args.socket = Some(sock);
        } else {
            let gateway_url = args
                .serverless_url
                .clone()
                .or_else(|| optional_env(crate::serverless_client::SERVERLESS_URL_ENV))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| crate::serverless_client::DEFAULT_SERVERLESS_URL.to_string());
            // Fail fast on the local precondition (no account token), but keep
            // the gateway round trip (~850ms when the grant cache misses) off
            // the critical path so the TUI renders immediately. Sessions run
            // on the local daemon, so nothing before first paint needs the
            // grant; the header picks up the grant env once it lands.
            #[cfg(unix)]
            let mobile_relay = matches!(
                &args.command,
                Some(Command::ApiBridge {
                    require_serverless_context: true,
                    ..
                })
            );
            #[cfg(not(unix))]
            let mobile_relay = false;
            let mobile_relay = mobile_relay
                || (headless_serverless_run
                    && optional_env("JCODE_SERVERLESS_VAULT_READ_ONLY").as_deref() == Some("1"));
            if !mobile_relay && crate::subscription_catalog::configured_api_key().is_none() {
                anyhow::bail!(
                    "No Jcode account token found. Sign in with `jcode login jcode` (or set JCODE_API_KEY) first."
                );
            }
            // Serverless sessions are served by a server owned by this run on
            // its own socket, booted with the grant so its provider routes
            // turns to the gateway. `startup` already applied `--socket`, so
            // point the client at the per-run socket here.
            if args.socket.is_none() {
                args.socket = Some(server::use_per_run_socket());
            }
            SERVERLESS_SERVER_PENDING.store(true, std::sync::atomic::Ordering::SeqCst);
            crate::startup_profile::mark("serverless_exchange_spawned");
            // Interactive launches run exchange and boot in the background so
            // the TUI paints immediately. API bridges await this same startup
            // before accepting clients.
            #[cfg(unix)]
            let interactive_background_boot = !headless_serverless_run
                && !matches!(&args.command, Some(Command::ApiBridge { .. }));
            #[cfg(not(unix))]
            let interactive_background_boot = !headless_serverless_run;
            let provider = args.provider;
            let model = args.model.clone();
            let provider_profile = args.provider_profile.clone();
            let startup = async move {
                let started = std::time::Instant::now();
                let exchange = tokio::time::timeout(SERVERLESS_EXCHANGE_TIMEOUT, async {
                    let provider = provider.as_arg_value();
                    if mobile_relay {
                        crate::serverless_client::bootstrap_mobile_relay(&gateway_url, provider)
                            .await
                    } else {
                        crate::serverless_client::bootstrap_serverless_tui_env(
                            &gateway_url,
                            provider,
                        )
                        .await
                    }
                })
                .await
                .map_err(|_| anyhow::anyhow!("timed out reaching {gateway_url}"))
                .and_then(|result| result)
                .context("serverless grant exchange failed");
                if let Err(error) = exchange {
                    if !interactive_background_boot {
                        return Err(error);
                    }
                    // Offline or gateway unreachable: keep the session usable
                    // by falling back to a plain local runtime on the same
                    // per-run socket instead of leaving the TUI with no server.
                    crate::logging::warn(&format!(
                        "serverless unavailable, falling back to local runtime: {error:#}"
                    ));
                    crate::serverless_client::clear_serverless_env();
                    spawn_owned_server_with_announce(
                        &provider,
                        model.as_deref(),
                        provider_profile.as_deref(),
                        false,
                    )
                    .await
                    .context("local fallback server failed to start")?;
                    return Ok(());
                }
                crate::logging::info(&format!(
                    "[TIMING] serverless grant ready: {}ms",
                    started.elapsed().as_millis()
                ));
                // Headless turns run through the gateway provider in-process.
                // Do not boot a daemon unless a tool explicitly needs one.
                if !headless_serverless_run {
                    // Interactive launches boot this after the TUI owns the
                    // terminal, so a stderr notice would be drawn over it.
                    spawn_owned_server_with_announce(
                        &provider,
                        model.as_deref(),
                        provider_profile.as_deref(),
                        !interactive_background_boot,
                    )
                    .await
                    .context("serverless server failed to start")?;
                }
                crate::logging::info(&format!(
                    "[TIMING] serverless runtime ready: {}ms",
                    started.elapsed().as_millis()
                ));
                Ok::<_, anyhow::Error>(())
            };
            // API bridges and headless runs have no first-paint requirement.
            // Await gateway readiness and propagate errors before accepting any
            // inference work. Never race bootstrap with a local initializer.
            #[cfg(unix)]
            let await_startup =
                headless_serverless_run || matches!(&args.command, Some(Command::ApiBridge { .. }));
            #[cfg(not(unix))]
            let await_startup = headless_serverless_run;
            if await_startup {
                await_serverless_startup(startup).await?;
                SERVERLESS_SERVER_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
            } else {
                crate::server_spawn::BACKGROUND_STARTUP.begin();
                tokio::spawn(async move {
                    let result = await_serverless_startup(startup).await;
                    if let Err(error) = &result {
                        crate::logging::warn(&format!("serverless startup failed: {error:#}"));
                    }
                    crate::server_spawn::BACKGROUND_STARTUP.finish(result);
                });
            }
        }
    }
    Ok(())
}

/// The SSH target for the serverless tunnel: the flag, else the environment.
/// There is no built-in host, because the tunnel forwards the local exec
/// worker and must only reach a machine the user named.
fn serverless_tunnel_host<'a>(flag: Option<&'a str>, env: Option<&'a str>) -> Result<&'a str> {
    let named = |host: &&str| !host.trim().is_empty();
    flag.filter(named).or(env.filter(named)).context(
        "No serverless host is set. Pass --serverless-host <user@host> or set JCODE_SERVERLESS_HOST.",
    )
}

fn ensure_serverless_runtime_tunnel(host_override: Option<&str>) -> Result<String> {
    const LOCAL_SOCK: &str = "/tmp/jcode-runtime-1.sock";
    const REMOTE_SOCK: &str = "/tmp/jcode-runtime-1.sock";
    const WORKER_PORT: u16 = 19788;

    // 1. Ensure local exec-worker TCP bridge is listening on 127.0.0.1:19788.
    if std::net::TcpStream::connect(("127.0.0.1", WORKER_PORT)).is_err() {
        let home = jcode_env::var("HOME").unwrap_or_else(|_| "/home/jeremy".to_string());
        let bridge = std::path::PathBuf::from(&home).join(".local/bin/jcode-local-exec-bridge.py");
        if bridge.exists() {
            if let Err(error) = jcode_env::command("python3")
                .arg(&bridge)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                crate::logging::warn(&format!("Cannot start local execution bridge: {error}"));
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }

    // 2. Ensure SSH tunnel to runtime-1 is forwarding the Unix socket + reverse worker port.
    #[cfg(unix)]
    let tunnel_alive = std::os::unix::net::UnixStream::connect(LOCAL_SOCK).is_ok();
    #[cfg(not(unix))]
    let tunnel_alive = false;

    if !tunnel_alive {
        if let Err(error) = std::fs::remove_file(LOCAL_SOCK)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error).context("Cannot remove stale serverless tunnel socket");
        }
        let env_host = optional_env("JCODE_SERVERLESS_HOST");
        let host = serverless_tunnel_host(host_override, env_host.as_deref())?;
        let status = jcode_env::command("ssh")
            .args([
                "-fN",
                "-o",
                "StrictHostKeyChecking=accept-new",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "ServerAliveInterval=30",
                "-L",
                &format!("{LOCAL_SOCK}:{REMOTE_SOCK}"),
                "-R",
                &format!("{WORKER_PORT}:127.0.0.1:{WORKER_PORT}"),
                host,
            ])
            .status()
            .with_context(|| format!("failed to start SSH tunnel to serverless runtime {host}"))?;
        if !status.success() {
            anyhow::bail!("SSH tunnel to serverless runtime {host} exited with {status}");
        }
    }

    Ok(LOCAL_SOCK.to_string())
}

#[cfg(test)]
mod tests {
    use super::serverless_tunnel_host;

    #[test]
    fn serverless_tunnel_needs_a_named_host() {
        assert!(serverless_tunnel_host(None, None).is_err());
        assert!(serverless_tunnel_host(Some(" "), Some("")).is_err());
        assert!(matches!(
            serverless_tunnel_host(Some("a@b"), Some("c@d")),
            Ok("a@b")
        ));
        // A blank flag falls back to the environment, not to a built-in host.
        assert!(matches!(
            serverless_tunnel_host(Some(" "), Some("c@d")),
            Ok("c@d")
        ));
    }
}
