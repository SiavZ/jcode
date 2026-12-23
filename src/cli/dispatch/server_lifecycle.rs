//! Purpose: Wait for the daemon, serialize Unix startup and gate CLI credential discovery.
//! Invariants: A live listener counts as running. Bootstrap credential detection requires an explicit request and automatic provider selection.
//! Outbound module/file tree:
//! src/cli/dispatch/server_lifecycle.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/startup_profile.rs
//! ├── crates/jcode-base/src/auth/claude.rs
//! ├── crates/jcode-base/src/auth/codex.rs
//! ├── crates/jcode-base/src/auth/copilot.rs
//! ├── crates/jcode-base/src/auth/mod.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/provider/openrouter.rs
//! ├── crates/jcode-base/src/provider_catalog.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: libc [runtime]
//! ├── external: std [runtime]
//! ├── external: tokio [runtime]
//! ├── src/cli/dispatch.rs
//! ├── src/cli/dispatch/server_lifecycle/spawn.rs
//! ├── src/cli/login.rs
//! ├── src/cli/output.rs
//! └── src/cli/provider_init.rs
//! Inbound consuming file tree:
//! src/cli/dispatch/server_lifecycle.rs
//! ├── src/cli/dispatch.rs
//! ├── src/cli/dispatch/api_bridge.rs
//! ├── src/cli/dispatch/command_dispatch.rs
//! ├── src/cli/dispatch/default_launch.rs
//! ├── src/cli/dispatch/server_commands.rs
//! ├── src/cli/dispatch/server_lifecycle/spawn.rs
//! └── src/cli/dispatch/serverless_launch.rs
use super::*;

mod spawn;
pub(crate) use spawn::spawn_server;
#[cfg(test)]
pub(super) use spawn::{ServerLifetime, serve_subcommand_args};
pub(super) use spawn::{
    register_on_demand_server_spawner_for_run, run_server_keepalive,
    spawn_owned_server_with_announce, spawn_server_with_executable,
};

/// A serverless API endpoint must never poll the local daemon spawner.
#[cfg(unix)]
pub(super) async fn prepare_api_daemon(
    serverless: bool,
    ready: impl std::future::Future<Output = bool>,
    spawn_local: impl std::future::Future<Output = Result<()>>,
) -> Result<()> {
    if serverless {
        if !ready.await {
            anyhow::bail!(
                "api: serverless daemon is unavailable, refusing to start a local daemon"
            );
        }
        return Ok(());
    }
    tokio::time::timeout(std::time::Duration::from_secs(30), spawn_local)
        .await
        .context("api --stdio: timed out starting the jcode server")?
}

pub(super) async fn await_serverless_startup(
    startup: impl std::future::Future<Output = Result<()>>,
) -> Result<()> {
    tokio::time::timeout(std::time::Duration::from_secs(30), startup)
        .await
        .context("serverless: timed out preparing the gateway runtime")?
}

pub(crate) async fn server_is_running() -> bool {
    server_is_running_at(&server::socket_path()).await
}

pub(super) async fn wait_for_existing_reload_server(context: &str) -> bool {
    if let Some(state) = server::recent_reload_state(std::time::Duration::from_secs(30)) {
        match state.phase {
            server::ReloadPhase::Starting => {
                crate::logging::info(&format!(
                    "Reload state=starting during {}; waiting for existing server to return",
                    context
                ));
                return wait_for_reloading_server().await;
            }
            server::ReloadPhase::Failed => {
                crate::logging::warn(&format!(
                    "Reload state=failed during {} on {}: {}; recent_state={}",
                    context,
                    server::socket_path().display(),
                    state
                        .detail
                        .unwrap_or_else(|| "unknown reload failure".to_string()),
                    server::reload_state_summary(std::time::Duration::from_secs(60))
                ));
            }
            server::ReloadPhase::SocketReady => {}
        }
    }

    false
}

pub(crate) async fn wait_for_resuming_server(context: &str, timeout: std::time::Duration) -> bool {
    let socket_path = server::socket_path();
    let start = std::time::Instant::now();
    let mut announced = false;

    while start.elapsed() < timeout {
        if server_is_running_at(&socket_path).await {
            crate::logging::info(&format!(
                "Server became available during resume wait for {} after {}ms",
                context,
                start.elapsed().as_millis()
            ));
            return true;
        }

        if !announced {
            crate::logging::info(&format!(
                "Server not ready during {}; waiting up to {}ms for a resumed/reloading server before spawning a replacement",
                context,
                timeout.as_millis()
            ));
            announced = true;
        }

        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    false
}

pub(crate) async fn wait_for_reloading_server() -> bool {
    match server::await_reload_handoff(&server::socket_path(), std::time::Duration::from_secs(30))
        .await
    {
        server::ReloadWaitStatus::Ready => true,
        server::ReloadWaitStatus::Failed(detail) => {
            crate::logging::warn(&format!(
                "Reload handoff failed while waiting for server on {}: {}; recent_state={}",
                server::socket_path().display(),
                detail.unwrap_or_else(|| "unknown reload failure".to_string()),
                server::reload_state_summary(std::time::Duration::from_secs(60))
            ));
            false
        }
        server::ReloadWaitStatus::Idle => false,
        server::ReloadWaitStatus::Waiting { .. } => false,
    }
}

pub(super) async fn server_is_running_at(path: &std::path::Path) -> bool {
    // Check liveness before performing a protocol handshake. On Windows the
    // named pipe may be busy while another client is connecting; that already
    // proves a daemon exists, while a handshake connect can otherwise wait in
    // the transport's ERROR_PIPE_BUSY retry loop and block server startup.
    server::has_live_listener(path).await || server::is_server_ready(path).await
}

#[cfg(unix)]
pub(super) fn spawn_lock_path(socket_path: &std::path::Path) -> std::path::PathBuf {
    std::path::PathBuf::from(format!("{}.spawning", socket_path.display()))
}

#[cfg(unix)]
pub(super) struct SpawnLockGuard {
    _file: std::fs::File,
    path: std::path::PathBuf,
}

#[cfg(unix)]
impl Drop for SpawnLockGuard {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::warn(&format!(
                "Cannot remove spawn lock {}: {error}",
                self.path.display()
            ));
        }
    }
}

#[cfg(unix)]
pub(super) fn try_acquire_spawn_lock(path: &std::path::Path) -> Result<Option<SpawnLockGuard>> {
    use std::fs::OpenOptions;
    use std::os::fd::AsRawFd;

    // The client acquires this lock before the daemon creates its socket directory.
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create JCode runtime directory {}",
                parent.display()
            )
        })?;
    }
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    let fd = file.as_raw_fd();
    // SAFETY: `fd` belongs to `file`, which stays open for this call and then moves
    // into the guard. flock only takes an advisory lock and touches no memory.
    let ret = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
    if ret == 0 {
        Ok(Some(SpawnLockGuard {
            _file: file,
            path: path.to_path_buf(),
        }))
    } else {
        Ok(None)
    }
}

#[cfg(unix)]
pub(super) async fn acquire_spawn_lock_or_wait(
    socket_path: &std::path::Path,
) -> Result<Option<SpawnLockGuard>> {
    let lock_path = spawn_lock_path(socket_path);
    let wait_start = std::time::Instant::now();
    let wait_timeout = std::time::Duration::from_secs(10);
    let mut announced_wait = false;

    loop {
        if let Some(lock) = try_acquire_spawn_lock(&lock_path)? {
            return Ok(Some(lock));
        }

        if server_is_running_at(socket_path).await {
            return Ok(None);
        }

        if !announced_wait {
            output::stderr_info("Another client is starting the server, waiting...");
            announced_wait = true;
        }

        if wait_start.elapsed() >= wait_timeout {
            anyhow::bail!(
                "Timed out waiting for another client to start server at {}",
                socket_path.display()
            );
        }

        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

pub(crate) async fn maybe_prompt_server_bootstrap_login(
    provider_choice: &ProviderChoice,
) -> Result<()> {
    startup_profile::mark("cred_check_start");

    // Normal interactive launches perform onboarding inside the TUI, and an
    // explicit provider choice never needs auto-detection here. Avoid probing
    // every credential backend unless the caller explicitly opted into the
    // legacy headless CLI bootstrap flow. On Windows those reads may trigger
    // expensive security-product inspection even when credentials are already
    // configured, delaying every cold launch before the server is spawned.
    let cli_bootstrap_requested = jcode_env::var_os("JCODE_CLI_BOOTSTRAP_LOGIN").is_some();
    if !should_detect_cli_bootstrap_credentials(provider_choice, cli_bootstrap_requested) {
        startup_profile::mark("cred_check_done");
        return Ok(());
    }

    let cred_state = detect_bootstrap_credentials().await;
    startup_profile::mark("cred_check_done");

    // Onboarding now happens entirely inside the TUI. We deliberately do *not*
    // run the blocking CLI "Approve sources" import prompt or the
    // "Choose a provider" selection menu here: a brand-new user launches
    // straight into the TUI, which detects the missing credentials and walks
    // them through login / external-auth import / model selection in the guided
    // first-run flow. The server is happy to spawn unauthenticated and the TUI
    // drives `/login` from there.
    //
    // The only thing left to honor at the CLI layer is an explicit headless
    // bootstrap (e.g. CI / non-interactive provisioning), which opts in via the
    // `JCODE_CLI_BOOTSTRAP_LOGIN` env var.
    if cred_state.has_any {
        return Ok(());
    }

    if auth::AuthStatus::has_any_untrusted_external_auth() {
        provider_init::maybe_run_external_auth_auto_import_flow().await?;
        if detect_bootstrap_credentials().await.has_any {
            return Ok(());
        }
    }

    let provider = provider_init::prompt_login_provider_selection(
        &provider_catalog::server_bootstrap_login_providers(),
        "No credentials found. Let's log in!\n\nChoose a provider:",
    )?;
    login::run_login_provider(provider, None, login::LoginOptions::default()).await?;
    provider_init::apply_login_provider_profile_env(provider);
    output::stderr_blank_line();

    Ok(())
}

pub(super) fn should_detect_cli_bootstrap_credentials(
    provider_choice: &ProviderChoice,
    cli_bootstrap_requested: bool,
) -> bool {
    cli_bootstrap_requested && *provider_choice == ProviderChoice::Auto
}

pub(super) struct BootstrapCredentialState {
    pub(super) has_any: bool,
}

pub(super) async fn detect_bootstrap_credentials() -> BootstrapCredentialState {
    let (has_claude, has_openai) = tokio::join!(
        tokio::task::spawn_blocking(|| auth::claude::load_credentials().is_ok()),
        tokio::task::spawn_blocking(|| auth::codex::load_credentials().is_ok()),
    );
    let has_claude = has_claude.unwrap_or(false);
    let has_openai = has_openai.unwrap_or(false);
    let has_openrouter = provider::openrouter::has_credentials();
    let has_copilot = auth::copilot::has_copilot_credentials();
    let has_api_key = jcode_env::var("ANTHROPIC_API_KEY").is_ok();

    BootstrapCredentialState {
        has_any: has_claude || has_openai || has_openrouter || has_copilot || has_api_key,
    }
}
