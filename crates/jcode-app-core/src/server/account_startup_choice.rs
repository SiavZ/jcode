// Purpose: Validate the original route and login before applying or acknowledging a startup receipt.
// Invariants: Recheck connection, runtime generation, window revision and verified CLI completion even on replay.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup/identity.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup_cli_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_control.rs
// └── crates/jcode-app-core/src/server/account_startup_tests.rs
use super::*;

fn validate_choice(receipt: &Receipt, state: &State, agent: &Agent) -> Result<()> {
    valid(receipt)?;
    ensure!(!state.cancelled, "Startup account attempt was cancelled");
    ensure!(
        state.session.as_deref() == Some(agent.session_id()),
        "Startup attempt is no longer attached to this session"
    );
    let captured = receipt
        .captured
        .as_ref()
        .map_err(|message| anyhow::anyhow!("{message}"))?;
    let observer = agent.server_turn_observer();
    let revision = observer.user_choice_revision();
    ensure!(revision < u64::MAX, "Window choice generation exhausted");
    ensure!(
        state.generation.as_deref() == Some(observer.runtime_generation()),
        "Window runtime changed before account selection"
    );
    account_selectors::normalize(&captured.pins)?;
    if let Some(applied) = &state.applied {
        ensure!(
            applied.matches(agent),
            "Window selection or runtime changed after accounts were applied; restart with an explicit account choice"
        );
    } else {
        ensure!(
            match &captured.origin {
                Origin::Live(generation, before) =>
                    generation == observer.runtime_generation() && *before == revision,
                Origin::Dormant(saved) => {
                    let mut current = SavedChoice::of(agent.session_for_split());
                    if saved.model.is_none()
                        && agent.restored_default_model().is_some()
                        && current.model.as_deref() == agent.restored_default_model()
                    {
                        current.model = None;
                    }
                    revision == 0 && *saved == current
                }
                Origin::New => revision == 0,
            },
            "Window selection changed before accounts could be applied"
        );
        if let Some(source) = &captured.cli_source {
            ensure!(
                source.current_matches(agent.provider_handle().as_ref()),
                "Claude login source route changed before activation"
            );
        }
    }
    Ok(())
}

pub(super) fn snapshot(receipt: &Receipt, state: &State, agent: &Agent) -> serde_json::Value {
    let mut data = serde_json::json!({"startup_account": {"attempt": receipt.request.attempt, "session_id": agent.session_id()}});
    if state.applied.is_some() {
        data["startup_account"]["applied"] = true.into();
        data["account_window"] = serde_json::json!({"session_id": agent.session_id(), "account_labels": crate::session_accounts::account_infos_with_pins(agent.provider_handle().as_ref(), &agent.session_for_split().account_pins), "account_failover": agent.account_failover()});
    }
    data
}

pub(super) fn acknowledge(
    receipt: &Receipt,
    connection: &str,
    agent: &Agent,
) -> Result<serde_json::Value> {
    let state = receipt
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure!(
        state.connection == connection,
        "Startup connection was superseded"
    );
    validate_choice(receipt, &state, agent)?;
    if let Some((path, fingerprint)) = &state.completion {
        crate::auth::claude_cli_completion::with_verified_login_receipt(
            path,
            &receipt.request.attempt,
            fingerprint,
            |_| Ok(()),
        )?;
    }
    Ok(snapshot(receipt, &state, agent))
}

pub(super) fn apply(
    receipt: &Receipt,
    connection: &str,
    agent: &mut Agent,
    cli_receipt: Option<(&std::path::Path, &str)>,
) -> Result<serde_json::Value> {
    let _mutation = agent.claim_runtime_mutation()?;
    let mut state = receipt
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure!(
        state.connection == connection,
        "Startup connection was superseded"
    );
    validate_choice(receipt, &state, agent)?;
    let captured = receipt
        .captured
        .as_ref()
        .map_err(|message| anyhow::anyhow!("{message}"))?;
    match receipt.kind {
        Kind::Startup => {
            ensure!(cli_receipt.is_none(), "Startup receipt kind changed");
            if state.applied.is_none() {
                agent.apply_startup_account_pins(&captured.pins, captured.model.as_deref())?;
            }
        }
        Kind::Cli => {
            let (path, fingerprint) = cli_receipt.context("Missing Claude login completion")?;
            if let Some((previous_path, previous_fingerprint)) = &state.completion {
                ensure!(
                    previous_path == path && previous_fingerprint == fingerprint,
                    "Claude login completion source changed"
                );
            }
            crate::auth::claude_cli_completion::with_verified_login_receipt(
                path,
                &receipt.request.attempt,
                fingerprint,
                |completed| {
                    if state.applied.is_none()
                        && captured
                            .cli_source
                            .as_ref()
                            .is_some_and(|source| source.activate_claude)
                    {
                        agent.apply_completed_claude_login(completed.saved_account.as_deref())?;
                    }
                    Ok(())
                },
            )?;
            state
                .completion
                .get_or_insert_with(|| (path.to_owned(), fingerprint.to_owned()));
        }
    }
    if state.applied.is_none() {
        state.applied = Some(Applied::of(agent));
    }
    Ok(snapshot(receipt, &state, agent))
}
