// Purpose: Match the parsed subcommand and call its handler.
// Invariants: No subcommand means the default interactive launch.
// Outbound module/file tree:
// src/cli/dispatch/command_dispatch.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// ├── src/cli/account.rs
// ├── src/cli/acp.rs
// ├── src/cli/args.rs
// ├── src/cli/cloud_move.rs
// ├── src/cli/commands.rs
// ├── src/cli/commands/build_store.rs
// ├── src/cli/debug.rs
// ├── src/cli/dispatch/api_bridge.rs
// ├── src/cli/dispatch/default_launch.rs
// ├── src/cli/dispatch/login_command.rs
// ├── src/cli/dispatch/provider_commands.rs
// ├── src/cli/dispatch/server_commands.rs
// ├── src/cli/dispatch/server_lifecycle.rs
// ├── src/cli/dispatch/subcommand_mapping.rs
// ├── src/cli/hot_exec.rs
// ├── src/cli/mcp.rs
// ├── src/cli/plugin.rs
// ├── src/cli/provider_doctor.rs
// ├── src/cli/provider_init.rs
// ├── src/cli/selfdev.rs
// ├── src/cli/telemetry.rs
// ├── src/cli/trust.rs
// └── src/cli/tui_launch.rs
use anyhow::Result;

#[cfg(unix)]
use super::api_bridge;
use super::default_launch::run_default_command;
use super::server_lifecycle::register_on_demand_server_spawner_for_run;
use super::subcommand_mapping::{
    map_ambient_subcommand, map_cloud_sessions_subcommand, map_memory_subcommand,
    map_transcript_mode,
};
use super::{login_command, provider_commands, server_commands};
use crate::cli::args::{
    AccountCommand, Args, CloudCommand, Command, CompanionArgs, ModelCommand, ProviderDoctorArgs,
    ReplayArgs, RestartCommand, SessionCommand,
};
use crate::cli::{account, acp, commands, debug, hot_exec, provider_init, selfdev, tui_launch};
use crate::{agent, setup_hints, tui};

/// Run the subcommand, or the default interactive launch when there is none.
/// `run_main` has already applied the global flags.
pub(super) async fn run_command(args: Args) -> Result<()> {
    match args.command {
        Some(Command::Plugin(plugin)) => crate::cli::plugin::run(plugin, args.cwd.as_deref())?,
        Some(Command::Mcp { action }) => crate::cli::mcp::run(action).await?,
        Some(Command::Trust { action }) => crate::cli::trust::run_trust_command(action)?,
        Some(Command::Serve {
            temporary_server,
            owner_pid,
            temp_idle_timeout_secs,
            server_name,
        }) => {
            server_commands::run_serve(
                temporary_server,
                owner_pid,
                temp_idle_timeout_secs,
                server_name,
                &args.provider,
                args.model.as_deref(),
            )
            .await?;
        }
        Some(Command::Acp) => {
            acp::run_acp_command(
                args.provider,
                args.model.clone(),
                args.provider_profile.clone(),
                args.tool_profile.is_some(),
            )
            .await?;
        }
        Some(Command::Connect) => {
            tui_launch::run_client(args.resume.as_deref()).await?;
        }
        #[cfg(unix)]
        Some(Command::ApiBridge {
            api_socket,
            stdio,
            cleanup_on_eof,
            require_serverless_context,
        }) => {
            api_bridge::run_api_bridge(
                api_socket,
                stdio,
                cleanup_on_eof,
                require_serverless_context,
                args.serverless,
                &args.provider,
                args.model.as_deref(),
                args.provider_profile.as_deref(),
            )
            .await?;
        }
        Some(Command::Server { action }) => {
            server_commands::run_server_command(
                action,
                &args.provider,
                args.model.as_deref(),
                args.provider_profile.as_deref(),
            )
            .await?;
        }
        Some(Command::Run {
            account: _,
            effort,
            message,
            video,
            json,
            ndjson,
        }) => {
            // `jcode --account X run ...`: the global flag applies to run too;
            // a `run --account` value wins for the same provider.
            let pins = args.captured_account_pins.clone();
            register_on_demand_server_spawner_for_run(
                args.provider,
                args.model.clone(),
                args.provider_profile.clone(),
            );
            commands::run_single_message_command(
                &args.provider,
                args.model.as_deref(),
                args.resume.as_deref(),
                effort.as_deref(),
                commands::RunPrompt::load(message, &video)?,
                (json, ndjson),
                &pins,
            )
            .await?;
        }
        Some(command @ Command::Login { .. }) => {
            login_command::run_login_command(command, args.provider, args.model.clone()).await?;
        }
        Some(Command::Account { action }) => match action {
            AccountCommand::Login { no_browser } => account::run_login(no_browser).await?,
            AccountCommand::Status { json } => account::run_status(json).await?,
            AccountCommand::Manage => account::run_manage()?,
            AccountCommand::Logout => account::run_logout().await?,
        },
        Some(Command::Mobile { action }) => account::run_mobile(action).await?,
        Some(Command::Repl) => {
            let provider = provider_init::init_provider_for_run(
                &args.provider,
                args.model.as_deref(),
                true,
                &args.captured_account_pins,
            )
            .await?;
            let registry = crate::tool::Registry::new(provider.clone()).await;
            let mut agent = agent::Agent::new(provider, registry);
            agent.apply_startup_account_pins(&args.captured_account_pins, args.model.as_deref())?;
            agent.repl().await?;
        }
        Some(Command::Update {
            channel,
            prerelease,
            stable,
            set_channel_only,
        }) => {
            let resolved_channel = if prerelease {
                Some("preview")
            } else if stable {
                Some("stable")
            } else {
                channel.as_deref()
            };
            hot_exec::run_update(resolved_channel, set_channel_only)?;
        }
        Some(Command::Version { json }) => {
            commands::run_version_command(json)?;
        }
        Some(command @ (Command::PruneBuilds { .. } | Command::PublishBuild(_))) => {
            commands::build_store::run(command)?;
        }
        Some(Command::Usage { json }) => {
            commands::run_usage_command(json).await?;
        }
        Some(Command::Telemetry(action)) => crate::cli::telemetry::run(action)?,
        Some(Command::SelfDev { build }) => {
            selfdev::run_self_dev(build, args.resume).await?;
        }
        Some(Command::Debug {
            command,
            arg,
            session,
            socket,
            wait,
        }) => {
            debug::run_debug_command(&command, &arg, session, socket, wait).await?;
        }
        Some(Command::Auth(subcmd)) => {
            provider_commands::run_auth_command(subcmd, &args.provider).await?;
        }
        Some(Command::Provider(subcmd)) => {
            provider_commands::run_provider_command(subcmd, &args.provider, args.model.as_deref())
                .await?;
        }
        Some(Command::Memory(subcmd)) => {
            commands::run_memory_command(map_memory_subcommand(subcmd)).await?;
        }
        Some(Command::Session(subcmd)) => match subcmd {
            SessionCommand::Reselect {
                session,
                profile_model,
                confirm,
            } => {
                println!(
                    "{}",
                    crate::session::Session::reselect_gateway(
                        &session,
                        &profile_model,
                        confirm.as_deref()
                    )?
                );
            }
            SessionCommand::Rename {
                session,
                name,
                clear,
                json,
            } => commands::run_session_rename_command(&session, name.as_deref(), clear, json)?,
        },
        Some(Command::Ambient(subcmd)) => {
            commands::run_ambient_command(map_ambient_subcommand(subcmd)).await?;
        }
        Some(Command::Cloud(CloudCommand::Sessions { action })) => {
            commands::run_cloud_command(commands::CloudSubcommand::Sessions(
                map_cloud_sessions_subcommand(action),
            ))?;
        }
        Some(Command::Cloud(subcmd)) => {
            crate::cli::cloud_move::run_cli(subcmd)?;
        }
        Some(Command::Pair { list, revoke }) => {
            commands::run_pair_command(list, revoke)?;
        }
        Some(Command::Permissions) => {
            tui::permissions::run_permissions()?;
        }
        Some(Command::Transcript {
            text,
            mode,
            session,
        }) => {
            commands::run_transcript_command(text, map_transcript_mode(mode), session).await?;
        }
        Some(Command::Companion(CompanionArgs {
            status,
            no_voice,
            no_voice_waveform,
            no_voice_notifications,
            no_jarvis_fn_key,
            no_jarvis_fn_launch,
            no_open,
            no_spawn_terminal,
            no_lid,
            no_browser_updates,
        })) => {
            commands::run_companion_command(
                status,
                commands::CompanionFlags {
                    no_voice,
                    no_voice_waveform,
                    no_voice_notifications,
                    no_jarvis_fn_key,
                    no_jarvis_fn_launch,
                    no_open,
                    no_spawn_terminal,
                    no_lid,
                    no_browser_updates,
                },
            )
            .await?;
        }
        Some(Command::Dictate { r#type }) => {
            commands::run_dictate_command(r#type).await?;
        }
        Some(Command::SetupHotkey {
            listen_macos_hotkey,
            notify_cli_launch,
            listen_windows_hotkey,
            uninstall,
        }) => {
            setup_hints::run_setup_hotkey(
                listen_macos_hotkey,
                listen_windows_hotkey,
                uninstall,
                notify_cli_launch.as_deref(),
            )?;
        }
        Some(Command::SetupLauncher) => {
            setup_hints::run_setup_launcher()?;
        }
        Some(Command::Browser { action, browser }) => {
            commands::run_browser(&action, browser.as_deref()).await?;
        }
        Some(Command::Replay(ReplayArgs {
            session,
            swarm,
            export,
            speed,
            timeline,
            auto_edit,
            video,
            cols,
            rows,
            fps,
            centered,
            no_centered,
        })) => {
            let centered_override = if centered {
                Some(true)
            } else if no_centered {
                Some(false)
            } else {
                None
            };
            tui_launch::run_replay_command(
                &session,
                swarm,
                export,
                auto_edit,
                speed,
                timeline.as_deref(),
                video.as_deref(),
                cols,
                rows,
                fps,
                centered_override,
            )
            .await?;
        }
        Some(Command::Model(subcmd)) => match subcmd {
            ModelCommand::List {
                json,
                verbose,
                efforts,
            } => {
                commands::run_model_command(
                    &args.provider,
                    args.model.as_deref(),
                    json,
                    verbose,
                    efforts,
                )
                .await?;
            }
        },
        Some(Command::ProviderTestCoverage(coverage)) => {
            provider_commands::run_provider_test_coverage_command(coverage, args.model.clone())?;
        }
        Some(Command::ProviderDoctor(ProviderDoctorArgs {
            provider,
            tier,
            json,
        })) => {
            crate::cli::provider_doctor::run_provider_doctor_command(
                &provider,
                args.model.as_deref(),
                &tier,
                json,
            )
            .await?;
        }
        Some(Command::AuthTest(auth_test)) => {
            provider_commands::run_auth_test(auth_test, &args.provider, args.model.as_deref())
                .await?;
        }
        Some(Command::Restart { action }) => match action {
            RestartCommand::Save { auto_restore } => {
                commands::run_restart_save_command(auto_restore).await?
            }
            RestartCommand::Restore => commands::run_restart_restore_command()?,
            RestartCommand::Status => commands::run_restart_status_command()?,
            RestartCommand::Clear => commands::run_restart_clear_command()?,
        },
        Some(Command::Menubar { ensure, once, json }) => {
            if ensure {
                commands::ensure_menubar_helper_running();
            } else {
                commands::run_menubar_command(once, json)?;
            }
        }
        None => run_default_command(args).await?,
    }

    Ok(())
}
