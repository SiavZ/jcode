// Purpose: Run the daemon and the jcode server actions.
// Invariants: Serve is non-interactive. A persistent exec worker reconnects after every disconnect.
// Outbound module/file tree:
// src/cli/dispatch/server_commands.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/args.rs
// ├── src/cli/commands.rs
// ├── src/cli/dispatch.rs
// ├── src/cli/dispatch/server_lifecycle.rs
// ├── src/cli/provider_init.rs
// └── src/cli/ssh_transport.rs
use anyhow::{Context, Result};
use std::time::Instant;

use super::optional_env;
#[cfg(unix)]
use super::server_lifecycle::spawn_server_with_executable;
use super::server_lifecycle::{run_server_keepalive, spawn_server};
use crate::cli::args::ServerCommand;
use crate::cli::commands;
use crate::cli::provider_init::{self, ProviderChoice};
use crate::server;

/// `jcode serve`: run the daemon in this process.
pub(super) async fn run_serve(
    temporary_server: bool,
    owner_pid: Option<u32>,
    temp_idle_timeout_secs: Option<u64>,
    server_name: Option<String>,
    provider_choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<()> {
    let serve_start = Instant::now();
    crate::session::enable_daemon_snapshot_sharing();
    crate::env::set_var("JCODE_NON_INTERACTIVE", "1");
    if temporary_server {
        server::configure_temporary_server(owner_pid, temp_idle_timeout_secs);
    } else if !server::restore_legacy_server_lifetime(&server::socket_path()) {
        // Clients that never launch the TUI (Jcode Desktop, SDK, headless)
        // still talk to this daemon, so start the macOS menu bar session
        // indicator here too, not only on interactive TUI launches.
        commands::ensure_menubar_helper_running();
    }
    let provider_start = Instant::now();
    let provider = provider_init::init_provider_for_serve(provider_choice, model).await?;
    let provider_ms = provider_start.elapsed().as_millis();
    let server_new_start = Instant::now();
    let server = server::Server::new_with_name(provider, server_name);
    let server_new_ms = server_new_start.elapsed().as_millis();
    crate::logging::info(&format!(
        "[TIMING] serve bootstrap: provider_init={}ms, server_new={}ms, before_run={}ms",
        provider_ms,
        server_new_ms,
        serve_start.elapsed().as_millis()
    ));
    server.run().await?;
    Ok(())
}

/// `jcode server <action>`.
pub(super) async fn run_server_command(
    action: ServerCommand,
    provider_choice: &ProviderChoice,
    model: Option<&str>,
    provider_profile: Option<&str>,
) -> Result<()> {
    match action {
        #[cfg(unix)]
        ServerCommand::Stdio => {
            crate::env::set_var("JCODE_NON_INTERACTIVE", "1");
            tokio::time::timeout(
                std::time::Duration::from_secs(30),
                spawn_server_with_executable(
                    provider_choice,
                    model,
                    provider_profile,
                    Some(std::env::current_exe()?),
                ),
            )
            .await
            .map_err(|_| anyhow::anyhow!("server stdio: timed out starting the remote daemon"))??;
            crate::cli::ssh_transport::run_stdio(server::socket_path()).await?;
        }
        ServerCommand::Start { json } => {
            spawn_server(provider_choice, model, provider_profile).await?;
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "running",
                    })
                );
            } else {
                println!("Jcode server is running.");
            }
        }
        ServerCommand::ExecWorker {
            connect,
            session,
            grant,
            workdir,
            env_name,
            persist,
        } => {
            crate::env::set_var("JCODE_NON_INTERACTIVE", "1");
            if let Some(name) = env_name {
                crate::env::set_var(crate::tool::remote_exec::ENV_NAME_ENV, name);
            }
            if let Some(addr) = connect {
                let session_id = session
                    .ok_or_else(|| anyhow::anyhow!("--session is required with --connect"))?;
                let explicit_grant = grant.or_else(|| optional_env("JCODE_TENANT_GRANT"));
                loop {
                    // Without an explicit grant, mint one from the signed-in
                    // Jcode account (same tenant as the session owner).
                    let grant_token = match &explicit_grant {
                        Some(g) => g.clone(),
                        None => {
                            let token = crate::subscription_catalog::configured_api_key()
                                    .ok_or_else(|| {
                                        anyhow::anyhow!(
                                            "--grant (or JCODE_TENANT_GRANT) is required with --connect unless signed in (`jcode account login`)"
                                        )
                                    })?;
                            crate::serverless_client::exchange_grant(
                                &addr,
                                &token,
                                "anthropic",
                                Default::default(),
                            )
                            .await?
                            .grant
                        }
                    };
                    let result = crate::tool::remote_exec::connect_worker_to_gateway(
                        &addr,
                        &session_id,
                        &grant_token,
                        workdir.as_deref(),
                    )
                    .await;
                    if !persist {
                        result?;
                        break;
                    }
                    match result {
                        Ok(()) => eprintln!("execution worker disconnected; reconnecting"),
                        Err(error) => eprintln!("execution worker error: {error:#}; retrying"),
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                }
            } else {
                crate::tool::remote_exec::run_worker_stdio().await?;
            }
        }
        ServerCommand::ServerlessGateway {
            bind,
            storage_root,
            auth_proxy,
        } => {
            let bind_addr: std::net::SocketAddr = bind
                .or_else(|| optional_env("JCODE_GATEWAY_BIND"))
                .unwrap_or_else(|| "0.0.0.0:8788".to_string())
                .parse()
                .context("invalid gateway bind address")?;
            let storage_root = storage_root
                .or_else(|| {
                    jcode_env::var_os("JCODE_GATEWAY_STORAGE_ROOT").map(std::path::PathBuf::from)
                })
                .unwrap_or_else(|| std::path::PathBuf::from("/var/lib/jcode-serverless"));
            let proxy_endpoint = auth_proxy
                .or_else(|| optional_env("JCODE_AUTH_PROXY_URL"))
                .unwrap_or_else(|| "http://127.0.0.1:8787".to_string());
            let signing_key = crate::serverless::SecretString::new(
                jcode_env::var("JCODE_PROXY_SIGNING_KEY")
                    .context("JCODE_PROXY_SIGNING_KEY is required")?,
            );
            let signer = crate::serverless::auth_proxy::TenantGrantSigner::new(signing_key);
            let provider_factory = crate::serverless_runtime::byok_provider_factory();
            crate::serverless_runtime::mark_agent_gateway_process();
            let gw = crate::serverless_runtime::start_agent_gateway(
                bind_addr,
                storage_root,
                proxy_endpoint,
                signer,
                provider_factory,
            )
            .await?;
            eprintln!(
                "jcode serverless-gateway (agent runtime) listening on {}",
                gw.addr()
            );
            tokio::signal::ctrl_c().await?;
        }
        ServerCommand::Keepalive => {
            run_server_keepalive(provider_choice, model, provider_profile).await?;
        }
        ServerCommand::Promote { version, json } => {
            commands::run_server_promote_command(version.as_deref(), json)?;
        }
        ServerCommand::Reload { force, json } => {
            commands::run_server_reload_command(force, json).await?;
        }
        ServerCommand::Stop { force, json } => {
            commands::run_server_stop_command(force, json).await?;
        }
    }
    Ok(())
}
