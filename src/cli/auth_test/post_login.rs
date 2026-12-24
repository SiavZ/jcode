// Purpose: Validate a provider right after login, with or without a printed report.
// Invariants: The Claude Code CLI login is not validated with a live turn.
// Outbound module/file tree:
// src/cli/auth_test/post_login.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/auth_test.rs
// ├── src/cli/auth_test/probes.rs
// ├── src/cli/auth_test/run.rs
// ├── src/cli/auth_test/types.rs
// └── src/cli/provider_init.rs
use super::*;

pub(crate) async fn run_post_login_validation(
    provider: crate::provider_catalog::LoginProviderDescriptor,
) -> Result<()> {
    run_post_login_validation_inner(provider, true).await
}

pub(crate) async fn run_post_login_validation_quiet(
    provider: crate::provider_catalog::LoginProviderDescriptor,
) -> Result<()> {
    run_post_login_validation_inner(provider, false).await
}

async fn run_post_login_validation_inner(
    provider: crate::provider_catalog::LoginProviderDescriptor,
    verbose: bool,
) -> Result<()> {
    if provider.target == crate::provider_catalog::LoginProviderTarget::ClaudeCode {
        // The Claude Code CLI owns this login. A live validation turn would
        // spend subscription usage; `claude auth status` is the cheap check.
        if verbose {
            eprintln!(
                "\nSkipping runtime validation for Claude Code. Check the login with `claude auth status` (set CLAUDE_CONFIG_DIR for non-default instances)."
            );
        }
        return Ok(());
    }
    let Some(choice) = crate::cli::provider_init::choice_for_login_provider(provider) else {
        crate::logging::auth_event(
            "post_login_validation_skipped",
            provider.id,
            &[("reason", "no_runtime_provider_choice")],
        );
        if verbose {
            eprintln!(
                "\nSkipping automatic runtime validation for {}. Auto Import can add multiple providers; run `jcode auth-test --all-configured` to validate them.",
                provider.display_name
            );
        }
        return Ok(());
    };

    crate::cli::provider_init::apply_login_provider_profile_env(provider);
    crate::logging::auth_event(
        "post_login_validation_started",
        provider.id,
        &[("choice", choice.as_arg_value())],
    );

    if verbose {
        eprintln!(
            "\nValidating {} login with live auth/runtime checks...",
            provider.display_name
        );
    }

    let report = if let Some(target) = AuthTestTarget::from_provider_choice(&choice) {
        populate_auth_test_target_report(
            target,
            None,
            true,
            true,
            DEFAULT_AUTH_TEST_PROVIDER_PROMPT,
            DEFAULT_AUTH_TEST_TOOL_PROMPT,
            AuthTestProviderReport::new(target),
        )
        .await
    } else {
        populate_generic_auth_test_report(
            provider,
            choice,
            None,
            true,
            true,
            DEFAULT_AUTH_TEST_PROVIDER_PROMPT,
            DEFAULT_AUTH_TEST_TOOL_PROMPT,
            AuthTestProviderReport::new_generic(
                choice.as_arg_value().to_string(),
                generic_credential_paths_for_provider(provider),
            ),
        )
        .await
    };

    persist_auth_test_report(&report, None);
    let step_count = report.steps.len().to_string();
    crate::logging::auth_event(
        "post_login_validation_completed",
        provider.id,
        &[
            ("choice", choice.as_arg_value()),
            ("success", if report.success { "true" } else { "false" }),
            ("steps", step_count.as_str()),
        ],
    );
    if verbose {
        print_auth_test_reports(std::slice::from_ref(&report));
    }

    if report.success {
        Ok(())
    } else if AuthTestTarget::from_provider_choice(&choice).is_some() {
        anyhow::bail!(
            "Post-login validation failed for {}. Credentials were saved, but jcode could not verify runtime readiness. Re-run `jcode auth-test --provider {}` for details.",
            provider.display_name,
            choice.as_arg_value()
        )
    } else {
        anyhow::bail!(
            "Post-login validation failed for {}. Credentials were saved, but jcode could not verify runtime readiness. Re-test with `jcode --provider {} run \"Reply with exactly AUTH_TEST_OK and nothing else.\"` after fixing the provider/runtime.",
            provider.display_name,
            choice.as_arg_value()
        )
    }
}
