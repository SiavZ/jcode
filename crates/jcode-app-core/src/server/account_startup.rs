//! Purpose: Bind startup account and CLI login receipts to one home, window, runtime and connection.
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
use choice::{Applied, Origin, SavedChoice, SourceChoice};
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

fn capture(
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
                    crate::session::find_session_by_name_or_id(target)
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
                    Origin::Dormant(SavedChoice::of(
                        &crate::session::Session::load_startup_stub(target)?,
                    ))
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
        let pins = account_selectors::resolve(&input.selectors)?;
        let model = input
            .model
            .as_deref()
            .map(|model| account_selectors::capture_model(model, &pins))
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

pub(super) async fn receive(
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
        if state.session.as_deref() == Some(session) {
            if let Some(observer) = observer {
                state
                    .generation
                    .get_or_insert_with(|| observer.runtime_generation().into());
            }
        }
        prepared.initialization_guard = None;
    }
}
