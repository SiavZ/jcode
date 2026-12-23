// Purpose: Apply the global flags in order and hand the parsed command to its handler.
// Invariants: Offline commands run before any provider or daemon starts. The serverless choice is settled before launch.
// Outbound module/file tree:
// src/cli/dispatch.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/session_policy.rs
// ├── crates/jcode-app-core/src/startup_profile.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/args.rs
// ├── src/cli/auth_import.rs
// ├── src/cli/commands.rs
// ├── src/cli/dispatch/api_bridge.rs
// ├── src/cli/dispatch/command_dispatch.rs
// ├── src/cli/dispatch/default_launch.rs
// ├── src/cli/dispatch/login_command.rs
// ├── src/cli/dispatch/named_profiles.rs
// ├── src/cli/dispatch/provider_commands.rs
// ├── src/cli/dispatch/resume.rs
// ├── src/cli/dispatch/server_commands.rs
// ├── src/cli/dispatch/server_lifecycle.rs
// ├── src/cli/dispatch/serverless_launch.rs
// ├── src/cli/dispatch/subcommand_mapping.rs
// ├── src/cli/dispatch_debug_parent.rs
// ├── src/cli/dispatch_tests.rs
// ├── src/cli/hot_exec.rs
// ├── src/cli/login.rs
// ├── src/cli/output.rs
// ├── src/cli/plugin.rs
// ├── src/cli/provider_init.rs
// ├── src/cli/selfdev.rs
// ├── src/cli/ssh.rs
// ├── src/cli/trust.rs
// └── src/cli/tui_launch.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use anyhow::{Context, Result};
use std::process::Stdio;

use super::args::{
    AmbientCommand, Args, AuthCommand, CloudSessionsCommand, Command, MemoryCommand,
    TranscriptModeArg,
};
use crate::{auth, build, provider, provider_catalog, server, session, startup_profile};

use super::{commands, hot_exec, login, output, provider_init, selfdev, tui_launch};
use provider_init::ProviderChoice;

#[cfg(unix)]
mod api_bridge;
mod command_dispatch;
#[path = "dispatch_debug_parent.rs"]
mod debug_parent;
mod default_launch;
mod login_command;
mod provider_commands;
mod server_commands;
mod serverless_launch;

use command_dispatch::run_command;
use debug_parent::*;
use default_launch::client_initial_model_spec;
#[cfg(test)]
use default_launch::model_request_for_saved_route;
#[cfg(test)]
use provider_commands::auth_doctor_provider_arg;
use serverless_launch::{serverless_default_enabled, start_serverless_runtime};

/// Optional configuration may be absent, but invalid Unicode is diagnostic.
fn optional_env(key: &str) -> Option<String> {
    match jcode_env::var(key) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => {
            crate::logging::warn(&format!("Cannot read {key}: {error}"));
            None
        }
    }
}

#[cfg(unix)]
fn validate_serverless_context_guard(required: bool, serverless: bool) -> Result<()> {
    anyhow::ensure!(
        !required || serverless,
        "--require-serverless-context requires --serverless and cannot use local inference"
    );
    Ok(())
}

pub(crate) async fn run_main(mut args: Args) -> Result<()> {
    #[cfg(unix)]
    if let Some(Command::ApiBridge {
        require_serverless_context,
        ..
    }) = &args.command
    {
        validate_serverless_context_guard(
            *require_serverless_context,
            args.serverless && !args.no_serverless,
        )?;
    }
    args.validate_agent_profile_selection()
        .map_err(anyhow::Error::msg)?;
    if args.serverless {
        crate::env::set_var(
            crate::serverless_client::SERVERLESS_RUNTIME_ENV,
            "serverless",
        );
    }
    arm_debug_client_parent_death_signal();
    // Plugin management is filesystem-only and must not bootstrap providers or a daemon.
    if matches!(args.command, Some(Command::Plugin(_))) {
        let Some(Command::Plugin(plugin)) = args.command else {
            unreachable!("plugin command checked above");
        };
        return super::plugin::run(plugin, args.cwd.as_deref());
    }
    if !args.account.is_empty()
        && !matches!(args.command, Some(Command::Run { .. } | Command::Repl))
    {
        crate::tui::backend::set_startup_accounts(
            args.account.clone(),
            client_initial_model_spec(
                &args.provider,
                args.model.as_deref(),
                args.provider_profile.as_deref(),
            ),
        );
    }
    if args.ssh.is_some() {
        // A remote session ID and working directory belong to the remote host.
        // Do not run local resume lookup, provider bootstrap, or self-dev setup.
        return super::ssh::run(args).await;
    }
    // Import is a narrow stdin-only credential operation. Do not trigger config
    // migrations, provider discovery, or unrelated credential imports first.
    if let Some(Command::Auth(AuthCommand::Import { json, .. })) = &args.command {
        return super::auth_import::run(&args.provider, *json);
    }
    // Explicit MCP management is independent of provider profiles, sessions,
    // and the daemon. In particular, list must remain offline and scriptable.
    if super::trust::is_offline_command(args.command.as_ref()) {
        return super::trust::run_offline_command(args.command).await;
    }
    super::trust::maybe_prompt_for_project_trust(args.command.as_ref())?;
    // The standalone picker is the entire command, not a resume ID lookup.
    // In particular, cancelling it must not continue into provider/agent startup
    // with an empty session ID.
    if args.resume.as_deref() == Some("") {
        return tui_launch::list_sessions();
    }
    if args.account.is_empty() || matches!(args.command, Some(Command::Run { .. } | Command::Repl))
    {
        resolve_resume_arg(&mut args)?;
    }

    // One-time config migration: users whose config.toml still carries the old
    // baked-in `swarm_spawn_mode = "visible"` default get flipped to the
    // current `inline` default. Cheap (single file read, marker-gated), and it
    // must run before the config cache is first populated.
    crate::config::Config::migrate_legacy_swarm_spawn_mode_once();
    // One-time config migration: force idle_animation off for all existing
    // users; anyone re-enabling it afterwards keeps their choice.
    crate::config::Config::migrate_idle_animation_off_once();

    if let Some(profile_name) = args
        .provider_profile
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        provider_catalog::apply_named_provider_profile_env(profile_name)?;
        crate::env::set_var("JCODE_PROVIDER_PROFILE_NAME", profile_name);
        crate::env::set_var("JCODE_PROVIDER_PROFILE_ACTIVE", "1");
        args.provider = provider_choice_for_named_profile(profile_name);
    }

    if let Some(tool_profile) = args.tool_profile.as_deref() {
        crate::env::set_var("JCODE_TOOL_PROFILE", tool_profile);
    }
    if let Some(tools) = args.tools.as_deref() {
        crate::env::set_var("JCODE_TOOLS", tools);
    }
    if let Some(disabled_tools) = args.disabled_tools.as_deref() {
        crate::env::set_var("JCODE_DISABLED_TOOLS", disabled_tools);
    }
    if args.disable_base_tools {
        crate::env::set_var("JCODE_DISABLE_BASE_TOOLS", "1");
    }
    if let Some(mcp_tools) = args.mcp_tools.as_deref() {
        crate::env::set_var("JCODE_MCP_TOOLS", mcp_tools);
    }

    // Serverless is opt-in until its onboarding flow is ready for everyone.
    // Opt in with --serverless or JCODE_SERVERLESS=1.
    if should_default_to_serverless(
        args.serverless,
        args.no_serverless,
        args.command.is_some(),
        args.socket.is_some(),
        serverless_default_enabled,
    ) {
        args.serverless = true;
    }
    // Opting out has to clear inherited serverless state, not just skip the
    // opt-in above. `JCODE_SERVERLESS_*` is process-global and inherited, so a
    // client launched from a serverless session (or by the companion) still
    // carries a grant and `JCODE_SERVERLESS_RUNTIME`, and every session it
    // creates is labelled serverless however the flag was spelled.
    if args.no_serverless {
        crate::serverless_client::clear_serverless_env();
    }
    if let Some(owner) = hot_exec::take_local_resume(
        args.resume.as_deref(),
        args.no_serverless
            && !args.serverless
            && args.socket.is_none()
            && matches!(args.command, None | Some(Command::SelfDev { build: false })),
    ) {
        // This is a runtime switch, not a shared-server reload. The old
        // serverless process can still be serving another attached window.
        if args.command.is_some() {
            crate::env::set_var(selfdev::CLIENT_SELFDEV_ENV, "1");
        }
        server::use_local_resume_socket();
        spawn_owned_server_with_announce(&args.provider, None, None, false)
            .await
            .context("F2 could not start the local daemon. No continuation was sent")?;
        return tui_launch::run_tui_client(tui_launch::TuiLaunchOptions {
            resume_session: args.resume,
            local_resume_from: Some(owner),
            ..Default::default()
        })
        .await;
    }
    if args.serverless {
        // Explicit cloud intent wins over a saved/inherited local runtime.
        crate::env::set_var("JCODE_SERVERLESS_RUNTIME", "serverless");
    }
    start_serverless_runtime(&mut args).await?;
    if let Some(threshold) = args.mcp_tools_token_threshold {
        crate::env::set_var("JCODE_MCP_TOOLS_TOKEN_THRESHOLD", threshold.to_string());
    }
    if args.tool_profile.is_some()
        || args.tools.is_some()
        || args.disabled_tools.is_some()
        || args.disable_base_tools
        || args.mcp_tools.is_some()
        || args.mcp_tools_token_threshold.is_some()
    {
        crate::config::invalidate_config_cache();
    }

    run_command(args).await
}

#[path = "dispatch/named_profiles.rs"]
mod named_profiles;
use named_profiles::provider_choice_for_named_profile;
#[cfg(test)]
use named_profiles::provider_choice_for_named_profile_in;

mod resume;
use resume::resolve_resume_arg;
#[cfg(test)]
use resume::{ResumeResolutionFailureAction, resolve_resume_id, resume_resolution_failure_action};

mod subcommand_mapping;

mod server_lifecycle;
#[cfg(all(test, unix))]
use server_lifecycle::await_serverless_startup;
#[cfg(all(test, unix))]
use server_lifecycle::prepare_api_daemon;
use server_lifecycle::spawn_owned_server_with_announce;
#[cfg(test)]
use server_lifecycle::wait_for_existing_reload_server;
#[cfg(test)]
use server_lifecycle::{
    ServerLifetime, serve_subcommand_args, server_is_running_at,
    should_detect_cli_bootstrap_credentials, wait_for_reloading_server,
};
pub(crate) use server_lifecycle::{
    maybe_prompt_server_bootstrap_login, server_is_running, spawn_server, wait_for_resuming_server,
};
#[cfg(all(test, unix))]
use server_lifecycle::{spawn_lock_path, try_acquire_spawn_lock};

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod dispatch_tests;

/// Whether a launch should opt into serverless because the user's default
/// (`features.serverless` or `JCODE_SERVERLESS`) is on. An explicit
/// `--no-serverless` always wins over the default.
pub(crate) use crate::session_policy::should_default_to_serverless;
