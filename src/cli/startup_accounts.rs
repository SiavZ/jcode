//! Purpose: Capture standalone account proofs before provider startup can await or prompt.
use super::args::{Args, Command};
use crate::{auth::account_selectors, provider::AccountPin};
use anyhow::Result;
use std::collections::BTreeMap;

pub(super) fn prepare(args: &mut Args) -> Result<BTreeMap<String, AccountPin>> {
    let run_accounts = match &args.command {
        Some(Command::Run { account, .. }) => account.as_slice(),
        _ => &[],
    };
    let requested = !args.account.is_empty() || !run_accounts.is_empty();
    let serverless = args.serverless
        || jcode_env::var_os(crate::serverless_client::SERVERLESS_RUNTIME_ENV).is_some_and(
            |value| {
                value
                    .to_str()
                    .is_none_or(|value| value.trim().eq_ignore_ascii_case("serverless"))
            },
        )
        || jcode_env::var_os(crate::serverless_client::SERVERLESS_GRANT_ENV)
            .is_some_and(|value| value.to_str().is_none_or(|value| !value.trim().is_empty()));
    anyhow::ensure!(
        !requested
            || matches!(
                args.command,
                None | Some(
                    Command::Run { .. }
                        | Command::Repl
                        | Command::Connect
                        | Command::SelfDev { .. }
                )
            ),
        "--account selects a session; use it with the interactive client, run, repl, connect, or self-dev"
    );
    anyhow::ensure!(
        !requested || !serverless,
        "--account cannot be used with --serverless"
    );
    anyhow::ensure!(
        !requested || args.resume.as_deref() != Some(""),
        "--account requires a concrete --resume session ID, not the session picker"
    );
    if serverless || !matches!(args.command, Some(Command::Run { .. } | Command::Repl)) {
        return Ok(BTreeMap::new());
    }
    let mut pins = account_selectors::resolve(&args.account)?;
    pins.extend(account_selectors::resolve(run_accounts)?);
    args.model = args
        .model
        .as_deref()
        .map(|model| account_selectors::capture_model(model, &mut pins))
        .transpose()?;
    Ok(pins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::parse_args;

    #[test]
    fn serverless_qualified_model_never_resolves_a_local_account() {
        for command in ["run", "repl"] {
            let mut values = vec![
                "jcode",
                "--serverless",
                "--model",
                "openai-oauth@missing-gateway-account:future-model",
                command,
            ];
            if command == "run" {
                values.push("fixture");
            }
            let mut args = parse_args(values).unwrap();
            let original = args.model.clone();
            assert!(prepare(&mut args).unwrap().is_empty());
            assert_eq!(args.model, original);
        }
        let mut args = parse_args(["jcode", "--serverless", "--account", "local", "repl"]).unwrap();
        assert!(
            prepare(&mut args).is_err(),
            "serverless must still reject explicit local account flags"
        );
    }
    #[test]
    fn inherited_gateway_intent_preserves_raw_models_and_rejects_local_accounts() {
        let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        for (key, value) in [
            (
                crate::serverless_client::SERVERLESS_RUNTIME_ENV,
                "serverless",
            ),
            (
                crate::serverless_client::SERVERLESS_GRANT_ENV,
                "fixture-grant",
            ),
        ] {
            crate::env::set_var(key, value);
            let mut args = parse_args([
                "jcode",
                "--model",
                "claude-oauth@missing-cloud-account:future-model",
                "repl",
            ])
            .unwrap();
            let original = args.model.clone();
            assert!(prepare(&mut args).unwrap().is_empty());
            assert_eq!(args.model, original);
            let mut local = parse_args(["jcode", "--account", "local", "repl"]).unwrap();
            assert!(prepare(&mut local).is_err());
            crate::env::remove_var(key);
        }
    }
}
