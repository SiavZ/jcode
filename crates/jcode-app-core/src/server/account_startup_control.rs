// Purpose: Bind and cancel CLI attempts and queue attached account mutations without blocking the connection reader.
// Invariants: Validate ownership again after acquiring the agent and retire superseded bindings before reuse.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup_control.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/provider_control/deferred_operations.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/account_startup_control.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup_cli_tests.rs
// └── crates/jcode-app-core/src/server/account_startup_replay_tests.rs
//! Handle receipt commands without holding the connection loop behind a busy Agent.
use super::*;

pub(super) fn retire(receipt: &Receipt) {
    let mut state = receipt
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.cancelled = true;
    state.connection.clear();
}

pub(super) fn bind_cli(
    receipt: Arc<Receipt>,
    current: &mut Option<Prepared>,
    connection: &str,
    client: Option<&str>,
    session: &str,
    sessions: &SessionAgents,
) -> Result<()> {
    valid(&receipt)?;
    ensure!(
        client == Some(receipt.request.client_instance_id.as_str()),
        "Claude login client changed"
    );
    ensure!(
        receipt.request.target_session_id.as_deref() == Some(session),
        "Claude login target changed"
    );
    let captured = receipt
        .captured
        .as_ref()
        .map_err(|message| anyhow::anyhow!("{message}"))?;
    ensure!(
        captured.target.as_deref() == Some(session),
        "Claude login session changed"
    );
    let observer = sessions
        .turn_observer(session)
        .context("Claude login runtime is no longer live")?;
    {
        let mut state = receipt
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure!(!state.cancelled, "Claude login was cancelled");
        if let Some(generation) = &state.generation {
            ensure!(
                generation == observer.runtime_generation(),
                "Claude login runtime changed"
            );
        }
        state.session = Some(session.into());
        state
            .generation
            .get_or_insert_with(|| observer.runtime_generation().into());
        state.connection = connection.into();
    }
    if current
        .as_ref()
        .is_some_and(|old| Arc::ptr_eq(&old.receipt, &receipt))
    {
        return Ok(());
    }
    if let Some(old) = current.take() {
        retire(&old.receipt);
    }
    *current = Some(Prepared {
        receipt,
        connection: connection.into(),
        initialization_guard: None,
    });
    Ok(())
}

fn cancel(attempt: &str, client: Option<&str>, session: &str) -> Result<serde_json::Value> {
    ensure!(
        uuid::Uuid::parse_str(attempt).is_ok(),
        "Invalid Claude login attempt"
    );
    let key = (
        std::path::absolute(crate::storage::jcode_dir()?)?,
        client
            .context("Claude login requires a client identity")?
            .into(),
        attempt.into(),
    );
    let receipt = RECEIPTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
        .cloned();
    if let Some(receipt) = receipt {
        ensure!(
            receipt.kind == Kind::Cli
                && receipt.request.target_session_id.as_deref() == Some(session),
            "Claude login cancellation belongs to another session"
        );
        retire(&receipt);
    }
    Ok(
        serde_json::json!({"startup_account": {"attempt": attempt, "session_id": session, "cancelled": true}}),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "receipt controls bind the existing connection identity, session registry, Agent and event channel"
)]
pub(in crate::server) fn handle_attached(
    request: &Request,
    startup: &Option<Prepared>,
    cli: &mut Option<Prepared>,
    sessions: &SessionAgents,
    agent: &Arc<Mutex<Agent>>,
    connection: &str,
    client: Option<&str>,
    session: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> bool {
    let Some(op) = operation(request) else {
        return false;
    };
    if !matches!(
        op,
        "startup-apply"
            | "startup-capture"
            | "startup-resume"
            | "cli-capture"
            | "cli-resume"
            | "cli-apply"
            | "cli-cancel"
    ) {
        return false;
    }
    let Request::RuntimeCommand { id, args, .. } = request else {
        unreachable!()
    };
    let id = *id;
    if op == "cli-cancel" {
        let result = if args.len() == 2 {
            cancel(&args[1], client, session)
        } else {
            Err(anyhow::anyhow!("Invalid Claude login cancellation"))
        };
        if tx
            .send(match result {
                Ok(data) => response(id, data),
                Err(message) => error(id, message),
            })
            .is_err()
        {
            crate::logging::debug("Claude login cancellation acknowledgement disconnected");
        }
        return true;
    }
    let result = (|| -> Result<_> {
        ensure!(
            !matches!(op, "startup-capture" | "startup-resume"),
            "Startup capture must precede Subscribe"
        );
        if matches!(op, "cli-capture" | "cli-resume") {
            let provider =
                super::super::client_state::agent_provider(agent).or_else(|| {
                    match agent.try_lock() {
                        Ok(agent) => Some(agent.provider_handle()),
                        Err(_) => None,
                    }
                });
            let receipt = capture(request, sessions, provider.as_deref())?;
            bind_cli(receipt.clone(), cli, connection, client, session, sessions)?;
            return Ok((receipt, None));
        }
        let (binding, expected_kind) = if op == "startup-apply" {
            (startup, Kind::Startup)
        } else {
            (&*cli, Kind::Cli)
        };
        let receipt = binding
            .as_ref()
            .context("No account capture on this connection")?
            .receipt
            .clone();
        ensure!(
            client == Some(receipt.request.client_instance_id.as_str()),
            "Account client changed"
        );
        ensure!(
            receipt
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .session
                .as_deref()
                == Some(session),
            "Account session changed"
        );
        ensure!(
            receipt.kind == expected_kind
                && args.get(1).map(String::as_str) == Some(receipt.request.attempt.as_str()),
            "Account attempt changed"
        );
        let completion = if expected_kind == Kind::Cli {
            ensure!(
                args.len() == 4 && args[2].len() <= 4096 && args[3].len() <= 256,
                "Invalid Claude login completion"
            );
            Some((PathBuf::from(&args[2]), args[3].clone()))
        } else {
            ensure!(args.len() == 2, "Invalid startup apply");
            None
        };
        Ok((receipt, completion))
    })();
    let (receipt, completion) = match result {
        Ok(result) => result,
        Err(message) => {
            if tx.send(error(id, message)).is_err() {
                crate::logging::debug("Account receipt rejection disconnected");
            }
            return true;
        }
    };
    let connection = connection.to_owned();
    let acknowledge_only = matches!(op, "cli-capture" | "cli-resume");
    super::super::provider_control::spawn_deferred_agent_mutation(
        "startup_accounts",
        id,
        agent.clone(),
        tx.clone(),
        move |agent, tx| {
            if tx.is_closed() {
                return;
            }
            let result = if acknowledge_only {
                choice::acknowledge(&receipt, &connection, agent)
            } else {
                choice::apply(
                    &receipt,
                    &connection,
                    agent,
                    completion
                        .as_ref()
                        .map(|(path, fingerprint)| (path.as_path(), fingerprint.as_str())),
                )
            };
            if tx
                .send(match result {
                    Ok(data) => response(id, data),
                    Err(message) => error(id, message),
                })
                .is_err()
            {
                crate::logging::debug("Account receipt acknowledgement disconnected");
            }
        },
    );
    true
}
