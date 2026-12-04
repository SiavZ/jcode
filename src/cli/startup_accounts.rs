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
        !requested || !args.serverless,
        "--account cannot be used with --serverless"
    );
    anyhow::ensure!(
        !requested || args.resume.as_deref() != Some(""),
        "--account requires a concrete --resume session ID, not the session picker"
    );
    if !matches!(args.command, Some(Command::Run { .. } | Command::Repl)) {
        return Ok(BTreeMap::new());
    }
    let mut pins = account_selectors::resolve(&args.account)?;
    pins.extend(account_selectors::resolve(run_accounts)?);
    args.model = args
        .model
        .as_deref()
        .map(|model| account_selectors::capture_model(model, &pins))
        .transpose()?;
    Ok(pins)
}
