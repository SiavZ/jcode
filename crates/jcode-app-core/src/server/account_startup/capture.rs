// Purpose: Capture the requested login records and the original window choice before startup subscription.
// Invariants: Bound inputs and outstanding receipts, observe revisions before lock waits and never recapture a missing resume attempt.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup/identity.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup_cli_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_control.rs
// └── crates/jcode-app-core/src/server/account_startup_replay_tests.rs
use super::*;

pub(super) fn capture(
    request: &Request,
    sessions: &SessionAgents,
    provider: Option<&dyn crate::provider::Provider>,
) -> Result<Arc<Receipt>> {
    let Request::RuntimeCommand { args, .. } = request else {
        anyhow::bail!("Missing startup command")
    };
    let (kind, resume) = match operation(request) {
        Some("startup-capture") => (Kind::Startup, false),
        Some("startup-resume") => (Kind::Startup, true),
        Some("cli-capture") => (Kind::Cli, false),
        Some("cli-resume") => (Kind::Cli, true),
        _ => anyhow::bail!("Invalid startup capture operation"),
    };
    ensure!(
        args.len() == 2 && args[1].len() <= 16_384,
        "Invalid startup account capture"
    );
    let input: StartupAccountRequest = serde_json::from_str(&args[1])?;
    ensure!(
        uuid::Uuid::parse_str(&input.attempt).is_ok()
            && !input.client_instance_id.is_empty()
            && input.client_instance_id.len() <= 256,
        "Invalid startup account attempt"
    );
    ensure!(
        if kind == Kind::Cli {
            input.selectors.is_empty() && input.model.is_none() && input.target_session_id.is_some()
        } else {
            !input.selectors.is_empty()
                && input.selectors.len() <= 3
                && input
                    .selectors
                    .iter()
                    .all(|value| !value.trim().is_empty() && value.len() <= 256)
        },
        "Use one startup account per provider"
    );
    ensure!(
        input
            .target_session_id
            .as_ref()
            .is_none_or(|value| !value.is_empty() && value.len() <= 256)
            && input
                .model
                .as_ref()
                .is_none_or(|value| !value.trim().is_empty() && value.len() <= 1024),
        "Invalid startup session or model"
    );
    let key = (
        std::path::absolute(crate::storage::jcode_dir()?)?,
        input.client_instance_id.clone(),
        input.attempt.clone(),
    );
    // Capture the choice revision before any receipt or Agent lock can wait.
    let pending = (|| -> Result<_> {
        ensure!(!resume, "Startup resume cannot recapture its origin");
        let target = input
            .target_session_id
            .as_deref()
            .map(|target| {
                if sessions.turn_observer(target).is_some() {
                    Ok(target.to_owned())
                } else {
                    crate::server::run_blocking_io(|| {
                        crate::session::find_session_by_name_or_id(target)
                    })
                }
            })
            .transpose()?;
        let origin = match target.as_deref() {
            Some(target) => match sessions.turn_observer(target) {
                Some(observer) => Origin::Live(
                    observer.runtime_generation().into(),
                    observer.user_choice_revision(),
                ),
                None => {
                    ensure!(
                        kind == Kind::Startup,
                        "Claude login requires a live session"
                    );
                    Origin::Dormant(SavedChoice::of(&crate::server::run_blocking_io(|| {
                        crate::session::Session::load_startup_stub(target)
                    })?))
                }
            },
            None => Origin::New,
        };
        let cli_source = if kind == Kind::Cli {
            Some(SourceChoice::of(
                provider.context("Claude login runtime provider is unavailable")?,
            ))
        } else {
            None
        };
        Ok((target, origin, cli_source))
    })();
    let mut receipts = RECEIPTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    receipts.retain(|_, receipt| receipt.created.elapsed() < MAX_AGE);
    if let Some(receipt) = receipts.get(&key) {
        ensure!(
            receipt.kind == kind && receipt.request == input,
            "Startup attempt arguments changed"
        );
        ensure!(
            !receipt
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .cancelled,
            "Startup account attempt was cancelled"
        );
        return Ok(receipt.clone());
    }
    ensure!(
        !resume,
        "Startup account receipt is missing or expired; restart with an explicit account choice"
    );
    ensure!(
        receipts.len() < 128,
        "Too many pending startup account attempts"
    );
    let captured = (|| -> Result<_> {
        let (target, origin, cli_source) = pending?;
        let mut pins = account_selectors::resolve(&input.selectors)?;
        let model = input
            .model
            .as_deref()
            .map(|model| account_selectors::capture_model(model, &mut pins))
            .transpose()?;
        Ok(Captured {
            target,
            pins,
            model,
            origin,
            cli_source,
        })
    })()
    .map_err(|error| format!("{error:#}"));
    let receipt = Arc::new(Receipt {
        home: key.0.clone(),
        created: Instant::now(),
        kind,
        request: input,
        captured,
        state: Default::default(),
        initialization: Arc::new(Mutex::new(())),
    });
    receipts.insert(key, receipt.clone());
    Ok(receipt)
}

pub(in crate::server) async fn receive(
    request: &Request,
    sessions: &SessionAgents,
    writer: &Arc<Mutex<crate::transport::WriteHalf>>,
    current: &mut Option<Arc<Receipt>>,
) -> Result<()> {
    let result = capture(request, sessions, None).and_then(|receipt| {
        ensure!(current.as_ref().is_none_or(|old| Arc::ptr_eq(old, &receipt)), "One startup attempt is allowed per connection");
        let captured = receipt.captured.as_ref().map_err(|message| anyhow::anyhow!("{message}"))?;
        let session = receipt.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).session.clone().or_else(|| captured.target.clone());
        let data = serde_json::json!({"startup_account": {"attempt": receipt.request.attempt, "session_id": session}});
        *current = Some(receipt);
        Ok(data)
    });
    write_direct_event(
        writer,
        &match result {
            Ok(data) => response(request.id(), data),
            Err(message) => error(request.id(), message),
        },
    )
    .await
}
