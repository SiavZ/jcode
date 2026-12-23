// Purpose: Run the auth, provider, coverage and auth-test commands.
// Invariants: A positional provider wins over the global provider flag.
// Outbound module/file tree:
// src/cli/dispatch/provider_commands.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/args.rs
// ├── src/cli/commands.rs
// └── src/cli/provider_init.rs
use anyhow::Result;
use std::io::IsTerminal;

use crate::cli::args::{AuthCommand, AuthTestArgs, ProviderCommand, ProviderTestCoverageArgs};
use crate::cli::commands;
use crate::cli::provider_init::ProviderChoice;

/// `jcode auth <action>`.
pub(super) async fn run_auth_command(
    subcmd: AuthCommand,
    provider_choice: &ProviderChoice,
) -> Result<()> {
    match subcmd {
        AuthCommand::Import { .. } => unreachable!("auth import handled before bootstrap"),
        AuthCommand::Status { json } => commands::run_auth_status_command(json)?,
        AuthCommand::Doctor {
            provider,
            validate,
            json,
        } => {
            let provider_arg = auth_doctor_provider_arg(provider.as_deref(), provider_choice);
            commands::run_auth_doctor_command(provider_arg, validate, json).await?
        }
    }
    Ok(())
}

/// `jcode provider <action>`.
pub(super) async fn run_provider_command(
    subcmd: ProviderCommand,
    provider_choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<()> {
    match subcmd {
        ProviderCommand::List { json } => {
            commands::run_provider_list_command(json)?;
        }
        ProviderCommand::Current { json } => {
            commands::run_provider_current_command(provider_choice, model, json).await?;
        }
        ProviderCommand::Add {
            name,
            base_url,
            model,
            context_window,
            api_key_env,
            api_key,
            api_key_stdin,
            no_api_key,
            auth,
            auth_header,
            env_file,
            set_default,
            overwrite,
            provider_routing,
            model_catalog,
            json,
        } => {
            commands::run_provider_add_command(commands::ProviderAddOptions {
                name,
                base_url,
                model,
                context_window,
                api_key_env,
                api_key,
                api_key_stdin,
                no_api_key,
                auth,
                auth_header,
                env_file,
                set_default,
                overwrite,
                provider_routing,
                model_catalog,
                json,
            })?;
        }
    }
    Ok(())
}

/// `jcode provider-test-coverage`. `global_model` is the global `--model` value.
pub(super) fn run_provider_test_coverage_command(
    command: ProviderTestCoverageArgs,
    global_model: Option<String>,
) -> Result<()> {
    let ProviderTestCoverageArgs {
        provider_query,
        model_query,
        coverage_file,
        coverage_limit,
    } = command;
    let coverage_path = coverage_file.as_deref().map(std::path::Path::new);
    let colorize = std::io::stdout().is_terminal()
        && jcode_env::var_os("NO_COLOR").is_none()
        && jcode_env::var_os("JCODE_NO_COLOR").is_none();
    if let Some(provider) = provider_query {
        let model = model_query
            .or(global_model)
            .unwrap_or_else(|| "*".to_string());
        let report = crate::live_tests::format_provider_test_coverage_report(
            &provider,
            &model,
            coverage_path,
        );
        print_provider_test_coverage_report(&report, colorize);
    } else {
        let (coverage, path) = crate::live_tests::load_coverage(coverage_path)?;
        let summary = crate::live_tests::strict_live_provider_model_coverage_summary(
            &coverage,
            path.display().to_string(),
        );
        let report = crate::live_tests::format_strict_live_provider_model_coverage_summary(
            &summary,
            coverage_limit,
        );
        print_provider_test_coverage_report(&report, colorize);
    }
    Ok(())
}

/// `jcode auth-test`.
pub(super) async fn run_auth_test(
    command: AuthTestArgs,
    provider_choice: &ProviderChoice,
    model: Option<&str>,
) -> Result<()> {
    let AuthTestArgs {
        login,
        all_configured,
        no_smoke,
        no_tool_smoke,
        prompt,
        json,
        output,
        coverage,
        context_audit,
        coverage_file,
        coverage_limit,
    } = command;
    if coverage {
        commands::run_auth_test_coverage_command(
            json,
            output.as_deref(),
            coverage_file.as_deref(),
            coverage_limit,
        )?;
    } else if context_audit {
        commands::run_auth_test_context_audit_command(
            provider_choice,
            all_configured,
            json,
            output.as_deref(),
        )
        .await?;
    } else {
        commands::run_auth_test_command(
            provider_choice,
            model,
            login,
            all_configured,
            no_smoke,
            no_tool_smoke,
            prompt.as_deref(),
            json,
            output.as_deref(),
        )
        .await?;
    }
    Ok(())
}

pub(super) fn auth_doctor_provider_arg<'a>(
    positional_provider: Option<&'a str>,
    global_provider: &'a ProviderChoice,
) -> Option<&'a str> {
    positional_provider.or_else(|| {
        if *global_provider == ProviderChoice::Auto {
            None
        } else {
            Some(global_provider.as_arg_value())
        }
    })
}

fn print_provider_test_coverage_report(report: &str, colorize: bool) {
    if colorize {
        print!(
            "{}",
            crate::live_tests::colorize_provider_test_coverage_output(report)
        );
    } else {
        print!("{}", report);
    }
}
