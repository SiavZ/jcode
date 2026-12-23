// Purpose: Bind each startup account attempt to a home, client, session and runtime until disconnect.
// Invariants: Expire receipts after ten minutes and serialize initialization before attaching a subscriber.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup/identity.rs
// ├── crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/server/account_startup_control.rs
// ├── crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup/identity.rs
// ├── crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/server/account_startup_cli_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_control.rs
// ├── crates/jcode-app-core/src/server/account_startup_replay_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
use super::{SessionAgents, client_writer::write_direct_event};
use crate::{
    agent::Agent,
    auth::account_selectors,
    protocol::{Request, ServerEvent},
};
use account_selectors::StartupAccountRequest;
use anyhow::{Context, Result, ensure};
use jcode_provider_core::{AccountPin, CredentialMode};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex as StdMutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, OwnedMutexGuard, mpsc};

const MAX_AGE: Duration = Duration::from_secs(600);
type Pins = BTreeMap<String, AccountPin>;
type Key = (PathBuf, String, String);
type Receipts = HashMap<Key, Arc<Receipt>>;
static RECEIPTS: OnceLock<StdMutex<Receipts>> = OnceLock::new();
#[path = "account_startup_choice.rs"]
mod choice;
mod identity;
use identity::{Applied, Origin, SavedChoice, SourceChoice};
#[path = "account_startup_control.rs"]
mod control;
pub(super) use control::handle_attached;
#[cfg(test)]
#[path = "account_startup_tests.rs"]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Startup,
    Cli,
}
struct Captured {
    target: Option<String>,
    pins: Pins,
    model: Option<String>,
    origin: Origin,
    cli_source: Option<SourceChoice>,
}
#[derive(Default)]
struct State {
    session: Option<String>,
    generation: Option<String>,
    connection: String,
    cancelled: bool,
    applied: Option<Applied>,
    completion: Option<(PathBuf, String)>,
}
pub(super) struct Receipt {
    home: PathBuf,
    created: Instant,
    kind: Kind,
    request: StartupAccountRequest,
    captured: std::result::Result<Captured, String>,
    state: StdMutex<State>,
    initialization: Arc<Mutex<()>>,
}
pub(super) struct Prepared {
    receipt: Arc<Receipt>,
    connection: String,
    initialization_guard: Option<OwnedMutexGuard<()>>,
}
impl Prepared {
    fn deactivate(&self) {
        let mut state = self
            .receipt
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.connection == self.connection {
            state.connection.clear();
        }
    }
}
impl Drop for Prepared {
    fn drop(&mut self) {
        self.deactivate();
    }
}

pub(super) fn disconnected(prepared: &Option<Prepared>) {
    if let Some(prepared) = prepared {
        prepared.deactivate();
    }
}
pub(super) fn attachment_request(
    request: &Request,
    subscribed: bool,
    startup: &Option<Prepared>,
    cli: &Option<Prepared>,
) {
    if matches!(
        request,
        Request::ResumeSession { .. }
            | Request::Clear { .. }
            | Request::RewindCheckpoint { .. }
            | Request::Rewind { .. }
            | Request::RewindUndo { .. }
    ) || (subscribed && matches!(request, Request::Subscribe { .. }))
    {
        disconnected(startup);
        disconnected(cli);
    }
}
fn error(id: u64, error: impl std::fmt::Display) -> ServerEvent {
    ServerEvent::Error {
        id,
        message: error.to_string(),
        retry_after_secs: None,
        server_resumes: false,
    }
}
fn response(id: u64, data: serde_json::Value) -> ServerEvent {
    ServerEvent::RuntimeCommandResult {
        id,
        command: "ssh_account".into(),
        data,
        message: String::new(),
    }
}
fn valid(receipt: &Receipt) -> Result<()> {
    ensure!(
        receipt.home == std::path::absolute(crate::storage::jcode_dir()?)?,
        "Runtime account home changed during startup"
    );
    ensure!(
        receipt.created.elapsed() < MAX_AGE,
        "Startup account receipt expired"
    );
    Ok(())
}
fn operation(request: &Request) -> Option<&str> {
    match request {
        Request::RuntimeCommand { command, args, .. } if command == "ssh_account" => {
            args.first().map(String::as_str)
        }
        _ => None,
    }
}
pub(super) fn is_capture(request: &Request) -> bool {
    matches!(
        operation(request),
        Some("startup-capture" | "startup-resume")
    )
}

mod capture;
use capture::capture;
pub(super) use capture::receive;

pub(super) async fn prepare(
    receipt: Option<Arc<Receipt>>,
    request: &mut Request,
    connection: &str,
) -> Result<Option<Prepared>> {
    let Some(receipt) = receipt else {
        return Ok(None);
    };
    let initialization = receipt.initialization.clone().lock_owned().await;
    valid(&receipt)?;
    let Request::Subscribe {
        client_instance_id,
        target_session_id,
        ..
    } = request
    else {
        anyhow::bail!("Startup account capture must be followed by Subscribe")
    };
    ensure!(
        client_instance_id.as_deref() == Some(receipt.request.client_instance_id.as_str()),
        "Startup account client changed"
    );
    {
        let mut state = receipt
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure!(!state.cancelled, "Startup account attempt was cancelled");
        if state.session.is_none() {
            state.session = receipt
                .captured
                .as_ref()
                .map_err(|message| anyhow::anyhow!("{message}"))?
                .target
                .clone();
        }
        ensure!(
            *target_session_id == receipt.request.target_session_id
                || *target_session_id == state.session,
            "Startup account target changed"
        );
        *target_session_id = state.session.clone();
        state.connection = connection.into();
    }
    Ok(Some(Prepared {
        receipt,
        connection: connection.into(),
        initialization_guard: Some(initialization),
    }))
}

pub(super) fn registered(
    prepared: &mut Option<Prepared>,
    session: &str,
    observer: Option<crate::agent::TurnObserver>,
) {
    if let Some(prepared) = prepared {
        let mut state = prepared
            .receipt
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.session.get_or_insert_with(|| session.into());
        if state.session.as_deref() == Some(session)
            && let Some(observer) = observer
        {
            state
                .generation
                .get_or_insert_with(|| observer.runtime_generation().into());
        }
        prepared.initialization_guard = None;
    }
}
