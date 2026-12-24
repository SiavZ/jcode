//! Purpose: Launch shared or process-owned servers and maintain a healthy keepalive connection.
//! Invariants: Only shared launches wait for a reload handoff and remove session environment overrides. An unresponsive server loses its keepalive hold.
//! Outbound module/file tree:
//! src/cli/dispatch/server_lifecycle/spawn.rs
//! ├── crates/jcode-app-core/src/build.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/server_spawn.rs
//! ├── crates/jcode-app-core/src/serverless_client.rs
//! ├── crates/jcode-app-core/src/startup_profile.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: std [runtime]
//! ├── external: tokio [runtime]
//! ├── src/cli/dispatch/server_lifecycle.rs
//! ├── src/cli/output.rs
//! ├── src/cli/provider_init.rs
//! └── src/cli/selfdev.rs
//! Inbound consuming file tree:
//! src/cli/dispatch/server_lifecycle/spawn.rs
//! └── src/cli/dispatch/server_lifecycle.rs
use super::*;

pub(crate) async fn spawn_server(
    provider_choice: &ProviderChoice,
    model: Option<&str>,
    provider_profile: Option<&str>,
) -> Result<()> {
    spawn_server_with_executable(provider_choice, model, provider_profile, None).await
}

/// Lifecycle of a spawned `jcode serve` child.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ServerLifetime {
    /// The long-lived shared daemon: survives this process and serves later
    /// clients.
    #[default]
    Shared,
    /// The originating process may differ from the client doing a reconnect.
    OwnedBy(u32),
}

impl ServerLifetime {
    pub(in super::super) fn on_socket(self, socket: &std::path::Path) -> Self {
        server::per_run_server_owner(socket)
            .map(Self::OwnedBy)
            .unwrap_or(self)
    }
}

pub(in super::super) async fn spawn_server_with_executable(
    provider_choice: &ProviderChoice,
    model: Option<&str>,
    provider_profile: Option<&str>,
    executable: Option<std::path::PathBuf>,
) -> Result<()> {
    spawn_server_with_lifetime(
        provider_choice,
        model,
        provider_profile,
        executable,
        ServerLifetime::Shared,
        true,
    )
    .await
}

/// Start an ephemeral server owned by this process on the socket it dials.
///
/// Headless `jcode run` runs its agent in-process, so `--socket X` selects a
/// path that nothing ever binds and the `swarm` tool has no server to talk to
/// (issue #1748). This gives that run a server for as long as it lives: the
/// child is marked `--temporary-server --owner-pid <our pid>`, so it shuts
/// itself down within seconds of the run exiting.
///
/// The current executable is used deliberately instead of the shared-server
/// update candidate: a run started from a locally built binary must be served
/// by that same binary, or `--socket`-isolated self-dev checks would silently
/// measure the installed build (see AGENTS.md, "Verifying a change at
/// runtime").
pub(crate) async fn spawn_owned_server(
    provider_choice: &ProviderChoice,
    model: Option<&str>,
    provider_profile: Option<&str>,
) -> Result<()> {
    spawn_owned_server_with_announce(provider_choice, model, provider_profile, true).await
}

/// Like [`spawn_owned_server`], but lets callers that run after the TUI has
/// taken over the terminal (the background serverless boot) keep the startup
/// notice out of stderr, where it would be painted over the alternate screen.
pub(crate) async fn spawn_owned_server_with_announce(
    provider_choice: &ProviderChoice,
    model: Option<&str>,
    provider_profile: Option<&str>,
    announce: bool,
) -> Result<()> {
    spawn_server_with_lifetime(
        provider_choice,
        model,
        provider_profile,
        None,
        ServerLifetime::OwnedBy(std::process::id()),
        announce,
    )
    .await
}

/// Let a headless one-shot `jcode run` start a server on demand.
///
/// `jcode run` hosts its agent in-process, so there is no server for tools
/// that need one. Registering the spawner here (rather than at startup) keeps
/// it to the `run` command: interactive and client launches already bootstrap
/// a daemon through their own paths. Nothing is started by registering. The
/// first tool that cannot reach a server triggers the spawn, so runs that never
/// use `swarm` keep their current startup cost.
///
/// Which server gets started follows the dialed socket:
///
/// - Shared socket (no `--socket`): the long-lived daemon, exactly as
///   `jcode server start` or a TUI launch would start it. An ephemeral server
///   here would squat the path every later client uses and then vanish with
///   this run.
/// - Custom `--socket`: a server owned by this run. The caller asked for an
///   isolated socket, so nobody else is waiting on it, and the run must not
///   leave a daemon behind on a one-off path.
pub(in super::super) fn register_on_demand_server_spawner_for_run(
    provider_choice: ProviderChoice,
    model: Option<String>,
    provider_profile: Option<String>,
) {
    crate::server_spawn::register_on_demand_server_spawner(Box::new(move || {
        let model = model.clone();
        let provider_profile = provider_profile.clone();
        Box::pin(async move {
            let model = model.as_deref();
            let provider_profile = provider_profile.as_deref();
            if server::socket_path_is_custom() {
                spawn_owned_server(&provider_choice, model, provider_profile).await
            } else {
                spawn_server(&provider_choice, model, provider_profile).await
            }
        })
    }));
}

/// The `serve` subcommand argv for a spawned server of the given lifetime.
///
/// Split out so the contract with `Command::Serve` is testable without
/// starting a process.
pub(in super::super) fn serve_subcommand_args(lifetime: ServerLifetime) -> Vec<String> {
    let mut args = vec!["serve".to_string()];
    if let ServerLifetime::OwnedBy(owner_pid) = lifetime {
        args.push("--temporary-server".to_string());
        args.push("--owner-pid".to_string());
        args.push(owner_pid.to_string());
    }
    args
}

async fn spawn_server_with_lifetime(
    provider_choice: &ProviderChoice,
    model: Option<&str>,
    provider_profile: Option<&str>,
    executable: Option<std::path::PathBuf>,
    lifetime: ServerLifetime,
    announce: bool,
) -> Result<()> {
    let socket_path = server::socket_path();
    if server_is_running_at(&socket_path).await {
        startup_profile::mark("server_ready");
        return Ok(());
    }

    // Both TUI recovery paths call the default spawner, and another attached
    // client can get here first. The socket's explicit owner wins over either
    // caller's default, including on-demand tools from a secondary `run`.
    let lifetime = lifetime.on_socket(&socket_path);

    // The reload marker describes the shared daemon's handoff. An owned server
    // has no predecessor to wait for, and waiting on a marker written by the
    // shared daemon would stall this run for the handoff timeout.
    let awaits_reload_handoff = lifetime == ServerLifetime::Shared;

    if awaits_reload_handoff && wait_for_existing_reload_server("server spawn").await {
        startup_profile::mark("server_ready");
        return Ok(());
    }

    #[cfg(unix)]
    let _spawn_lock = acquire_spawn_lock_or_wait(&socket_path).await?;

    if server_is_running_at(&socket_path).await {
        startup_profile::mark("server_ready");
        return Ok(());
    }

    if awaits_reload_handoff && wait_for_existing_reload_server("server spawn after lock").await {
        startup_profile::mark("server_ready");
        return Ok(());
    }

    // A held daemon lock means a server already owns this socket, even though
    // nothing connects: it is between locking and binding, exiting, or wedged
    // with a full accept backlog. Wait for it to answer or let go of the lock,
    // as a spawned child that lost the lock race would, without spawning one.
    #[cfg(unix)]
    {
        let wait_start = std::time::Instant::now();
        while server::daemon_lock_is_held(&socket_path) {
            if server_is_running_at(&socket_path).await {
                startup_profile::mark("server_ready");
                return Ok(());
            }
            if wait_start.elapsed() >= std::time::Duration::from_secs(5) {
                anyhow::bail!(
                    "A jcode server holds the daemon lock for {} but does not accept connections. Not starting a second one; stop that server if it is stuck.",
                    socket_path.display()
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    startup_profile::mark("server_spawn_start");
    let notice = match lifetime {
        ServerLifetime::Shared => "Starting server...".to_string(),
        ServerLifetime::OwnedBy(_) => format!(
            "Starting a temporary server on {} for this run...",
            socket_path.display()
        ),
    };
    if announce {
        output::stderr_info(notice);
    } else {
        crate::logging::info(&notice);
    }
    let client_requested_selfdev = selfdev::client_selfdev_requested();
    let exe = match lifetime {
        ServerLifetime::OwnedBy(_) => std::env::current_exe(),
        ServerLifetime::Shared => executable
            .or_else(|| {
                build::shared_server_update_candidate(client_requested_selfdev)
                    .map(|(path, _)| path)
            })
            .map(Ok)
            .unwrap_or_else(std::env::current_exe),
    }
    .context("Could not determine executable path for server spawn")?;
    // Inherit the in-process env overlay (`jcode_env::set_var`), e.g. the
    // serverless grant an owned server needs to reach the gateway.
    let mut cmd = jcode_env::command(&exe);
    cmd.env_remove(selfdev::CLIENT_SELFDEV_ENV);
    cmd.env_remove("CLAUDE_CODE_FORK_SUBAGENT"); // Set per session, never per daemon.
    // The shared daemon outlives whichever client happened to start it, and it
    // is the process that creates sessions — so a serverless client's inherited
    // `JCODE_SERVERLESS_*` would pin *every* later session on that daemon to
    // serverless, including ones that asked for `--no-serverless`. An owned
    // server is different: a serverless run spawns it on its own per-pid socket
    // and it needs the grant to reach the gateway, so only the shared daemon is
    // sanitised.
    if lifetime == ServerLifetime::Shared {
        for key in crate::serverless_client::SERVERLESS_SESSION_ENV {
            cmd.env_remove(key);
        }
    }
    if client_requested_selfdev {
        cmd.env("JCODE_DEBUG_CONTROL", "1");
    }
    cmd.arg("--provider").arg(provider_choice.as_arg_value());
    // The interactive TUI owns first-run onboarding/login. Let the spawned
    // server boot with a deferred (credential-less) provider when nothing is
    // configured yet, instead of bailing; the TUI activates a provider via the
    // in-TUI `/login` flow. See init_provider_with_options.
    cmd.env("JCODE_DEFERRED_AUTH_BOOTSTRAP", "1");
    if let Some(provider_profile) = provider_profile {
        cmd.arg("--provider-profile").arg(provider_profile);
    }
    if let Some(model) = model {
        cmd.arg("--model").arg(model);
    }
    cmd.args(serve_subcommand_args(lifetime));
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());

    #[cfg(unix)]
    {
        server::spawn_server_notify(&mut cmd).await?;
        startup_profile::mark("server_ready");
    }
    #[cfg(not(unix))]
    {
        use std::io::Read;

        let mut child = cmd.spawn()?;
        let start = std::time::Instant::now();
        // Windows server bootstrap can legitimately take tens of seconds on
        // slow hosts (auth preflights + provider init were observed at 15-60s
        // on a Windows Server VPS, issue #503). The child's liveness is
        // checked every poll, so a generous budget only delays the error for
        // a genuinely hung server, while a crashed server still fails fast
        // with its stderr.
        let timeout = std::time::Duration::from_secs(120);
        while start.elapsed() < timeout {
            if server::has_live_listener(&socket_path).await {
                startup_profile::mark("server_ready");
                return Ok(());
            }

            if let Some(status) = child.try_wait()? {
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    if let Err(error) = pipe.read_to_string(&mut stderr) {
                        crate::logging::warn(&format!("Cannot read failed server stderr: {error}"));
                    }
                }
                let detail = stderr.trim();
                if detail.is_empty() {
                    anyhow::bail!("Server exited before becoming ready (status: {})", status);
                }
                anyhow::bail!(
                    "Server exited before becoming ready (status: {}). {}",
                    status,
                    detail
                );
            }

            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }

        anyhow::bail!(
            "Timed out waiting for server to become ready at {} after {}ms",
            server::socket_path().display(),
            timeout.as_millis()
        );
    }

    #[cfg(unix)]
    Ok(())
}

/// True when the shared server accepts a fresh connection and answers a ping.
///
/// A Ping is a one-shot control request, so sending it over the held keepalive
/// connection would make the server close that connection after replying.
/// Probe through a short-lived client instead.
async fn keepalive_server_answers_ping() -> bool {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut probe = server::Client::connect().await?;
        probe.ping().await
    })
    .await
    .is_ok_and(|result| result.unwrap_or(false))
}

pub(in super::super) async fn run_server_keepalive(
    provider_choice: &ProviderChoice,
    model: Option<&str>,
    provider_profile: Option<&str>,
) -> Result<()> {
    let mut owner_closed = tokio::task::spawn_blocking(|| {
        let mut stdin = std::io::stdin();
        let mut buffer = [0u8; 256];
        loop {
            match std::io::Read::read(&mut stdin, &mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
        }
    });
    let mut client: Option<server::Client> = None;
    let mut first_attempt = true;
    let mut unhealthy_server_hold_skip = false;

    loop {
        let delay = if first_attempt {
            first_attempt = false;
            std::time::Duration::ZERO
        } else if client.is_some() {
            std::time::Duration::from_secs(30)
        } else {
            std::time::Duration::from_secs(1)
        };
        tokio::select! {
            _ = &mut owner_closed => return Ok(()),
            _ = tokio::time::sleep(delay) => {
                if client.is_some() {
                    if keepalive_server_answers_ping().await {
                        continue;
                    }
                    // Release the hold before anything else. A server that has
                    // a listener but no longer answers must not be pinned: the
                    // held connection is what kept such zombies alive for days
                    // (issue #1887). Without it the server's idle exit can run.
                    client = None;
                    unhealthy_server_hold_skip = true;
                }
                if !server::has_live_listener(&server::socket_path()).await {
                    unhealthy_server_hold_skip = false;
                    if spawn_server(provider_choice, model, provider_profile).await.is_err() {
                        continue;
                    }
                } else if unhealthy_server_hold_skip {
                    // Give the unresponsive server one full interval with no
                    // hold so it can idle-exit before we probe it again.
                    unhealthy_server_hold_skip = false;
                    continue;
                }
                if keepalive_server_answers_ping().await
                    && let Ok(connected) = server::Client::connect().await
                {
                    client = Some(connected);
                }
            }
        }
    }
}
