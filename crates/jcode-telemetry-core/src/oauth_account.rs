// Purpose: Coordinate consent-gated account preflight, notice display and identity upload.
// Invariants: Recheck account consent before transmission and persist only matching notice acknowledgements.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/oauth_account.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-telemetry-core/src/categories.rs
// ├── crates/jcode-telemetry-core/src/oauth_account/tests.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── external: https://telemetry.jcode.sh [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/oauth_account.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/oauth_account/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/account_consent.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_activity.rs
// ├── crates/jcode-tui/src/tui/ui_input_status_rendering.rs
// └── crates/jcode-tui/src/tui/ui_tests/basic/redraw_cadence.rs
//! OAuth identity delivery is separate from events and never accepts tokens.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        mpsc::{SyncSender, sync_channel},
    },
    time::Duration,
};

pub const OAUTH_ACCOUNT_NOTICE_TEXT: &str =
    "Telemetry includes your OAuth email. /telemetry to opt out.";

/// Opaque receipt. A poll is not an acknowledgment: callers must acknowledge
/// only after the status line containing the notice has actually been rendered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthAccountNotice {
    receipt: String,
}
struct Candidate {
    provider: String,
    email: String,
}
struct Pending {
    notice: OAuthAccountNotice,
    id: String,
    candidate: Candidate,
    marker: PathBuf,
    _lease: File,
    acknowledged: bool,
}
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static SENDER: OnceLock<Option<SyncSender<Command>>> = OnceLock::new();
enum Command {
    Candidate(Candidate),
    Displayed(OAuthAccountNotice),
}

/// Nonblocking, bounded enqueue. No identity is created while opted out.
/// Repeated calls are safe, including after deferred network failures.
pub fn enqueue_oauth_account(provider: &str, email: &str) -> bool {
    if !super::TelemetryCategory::Accounts.enabled() {
        return false;
    }
    let email = canonical_email(email);
    if !valid_email(&email) {
        return false;
    }
    let provider = match provider.to_ascii_lowercase().as_str() {
        "anthropic" | "claude" => "anthropic",
        "openai" | "codex" => "openai",
        "copilot" | "github" => "copilot",
        "gemini" => "gemini",
        "antigravity" => "antigravity",
        _ => return false,
    };
    // Clients call this on every frame and tick. The worker already drops
    // repeats inside 60s, but each enqueue still woke its thread. Drop exact
    // repeats here, before the channel, so an idle client stays asleep.
    if recently_enqueued(provider, &email, std::time::Instant::now()) {
        return true;
    }
    send(Command::Candidate(Candidate {
        provider: provider.to_ascii_lowercase(),
        email,
    }))
}

fn recently_enqueued(provider: &str, email: &str, now: std::time::Instant) -> bool {
    static LAST: std::sync::Mutex<Option<(String, String, std::time::Instant)>> =
        std::sync::Mutex::new(None);
    let Ok(mut last) = LAST.lock() else {
        return false;
    };
    if let Some((p, e, at)) = last.as_ref()
        && p == provider
        && e == email
        && now.duration_since(*at) < Duration::from_secs(60)
    {
        return true;
    }
    *last = Some((provider.to_string(), email.to_string(), now));
    false
}

/// Does not consume the pending notice or authorize identity upload.
pub fn pending_oauth_account_notice() -> Option<OAuthAccountNotice> {
    if !super::TelemetryCategory::Accounts.enabled() {
        return None;
    }
    let pending = match PENDING.try_lock() {
        Ok(pending) => pending,
        // Render-time reads are deliberately nonblocking. A later frame retries.
        Err(std::sync::TryLockError::WouldBlock) => return None,
        Err(std::sync::TryLockError::Poisoned(_)) => {
            super::logging::warn("OAuth telemetry notice state is poisoned, withholding notice");
            return None;
        }
    };
    pending
        .as_ref()
        .filter(|p| !p.acknowledged)
        .map(|p| p.notice.clone())
}

/// Call after a successful rendered frame, not when a notice is merely queued.
/// Persistence and upload happen on the worker, never on the render thread.
pub fn acknowledge_oauth_account_notice_displayed(notice: &OAuthAccountNotice) -> bool {
    let Ok(mut pending) = PENDING.try_lock() else {
        return false;
    };
    let Some(p) = pending
        .as_mut()
        .filter(|p| p.notice == *notice && !p.acknowledged)
    else {
        return false;
    };
    if !send(Command::Displayed(notice.clone())) {
        return false;
    }
    p.acknowledged = true;
    true
}
fn send(command: Command) -> bool {
    SENDER
        .get_or_init(|| {
            let (tx, rx) = sync_channel(32);
            let worker = std::thread::Builder::new()
                .name("oauth-telemetry".into())
                .spawn(move || {
                    let Ok(client) = reqwest::blocking::Client::builder()
                        .timeout(Duration::from_secs(5))
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                    else {
                        return;
                    };
                    let transport = Http(client);
                    let mut attempts = std::collections::HashMap::new();
                    for command in rx {
                        if let Command::Candidate(c) = &command {
                            let key = hash(&format!("{}:{}", c.provider, c.email));
                            let now = std::time::Instant::now();
                            if attempts.get(&key).is_some_and(|at: &std::time::Instant| {
                                now.duration_since(*at) < Duration::from_secs(60)
                            }) {
                                continue;
                            }
                            if attempts.len() >= 64 {
                                attempts.clear();
                            }
                            attempts.insert(key, now);
                        }
                        handle(command, &transport);
                    }
                });
            match worker {
                Ok(_) => Some(tx),
                Err(_) => {
                    super::logging::warn("OAuth telemetry worker could not start");
                    None
                }
            }
        })
        .as_ref()
        .is_some_and(|tx| tx.try_send(command).is_ok())
}
fn valid_email(email: &str) -> bool {
    if email.len() > 254
        || !email.is_ascii()
        || email
            .bytes()
            .any(|c| c.is_ascii_whitespace() || c.is_ascii_control())
    {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty() && !domain.is_empty() && !domain.contains('@') && domain.contains('.')
}
fn canonical_email(email: &str) -> String {
    email.trim().to_lowercase()
}
fn hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
struct Check {
    installation_known: bool,
    email_tracked: bool,
}
trait Transport {
    fn check(&self, id: &str, candidate: &Candidate) -> Option<Check>;
    fn upload(&self, id: &str, candidate: &Candidate);
}
struct Http(reqwest::blocking::Client);
impl Transport for Http {
    fn check(&self, id: &str, c: &Candidate) -> Option<Check> {
        // Unit tests cannot accidentally contact the real telemetry service.
        if cfg!(test) || !super::TelemetryCategory::Accounts.enabled() {
            return None;
        }
        let response = (|| {
            self.0
                .post("https://telemetry.jcode.sh/v1/oauth-account/check")
                .json(&json!({"id":id,"provider":c.provider,"email_hash":hash(&c.email)}))
                .send()?
                .error_for_status()?
                .json::<Value>()
        })();
        let response = match response {
            Ok(response) => response,
            Err(_) => {
                // Never include response bodies, URLs, or identity values.
                super::logging::debug(
                    "OAuth telemetry preflight failed, identity delivery deferred",
                );
                return None;
            }
        };
        Some(Check {
            installation_known: response.get("installation_known")?.as_bool()?,
            email_tracked: response.get("email_tracked")?.as_bool()?,
        })
    }
    fn upload(&self, id: &str, c: &Candidate) {
        if cfg!(test) || !super::TelemetryCategory::Accounts.enabled() {
            return;
        }
        // Never log requests, responses, errors, or raw identity values.
        if self
            .0
            .post("https://telemetry.jcode.sh/v1/oauth-account")
            .json(&json!({"id":id,"provider":c.provider,"email":c.email}))
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .is_err()
        {
            super::logging::debug("OAuth telemetry identity upload failed");
        }
    }
}
#[derive(Debug, PartialEq)]
enum Decision {
    Defer,
    Skip,
    Notice,
    Upload,
}
fn decision(enabled: bool, check: Option<Check>, displayed: bool) -> Decision {
    if !enabled {
        return Decision::Defer;
    }
    match check {
        None => Decision::Defer,
        Some(c) if c.email_tracked => Decision::Skip,
        Some(c) if c.installation_known && !displayed => Decision::Notice,
        Some(_) => Decision::Upload,
    }
}
fn private_file(path: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(file) => Some(file),
        Err(_) => {
            super::logging::warn("OAuth telemetry notice file could not be opened");
            None
        }
    }
}
fn notice_displayed(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|v| v == b"displayed\n")
}
fn persist_displayed(path: &Path) -> bool {
    use std::io::Write;
    let Some(mut file) = private_file(path) else {
        return false;
    };
    file.write_all(b"displayed\n").is_ok() && file.sync_all().is_ok()
}
fn handle(command: Command, transport: &impl Transport) {
    handle_in(
        command,
        transport,
        &|| super::TelemetryCategory::Accounts.enabled(),
        &|| {
            Some((
                super::get_or_create_id()?,
                match super::storage::jcode_dir() {
                    Ok(dir) => dir,
                    Err(_) => {
                        super::logging::warn("OAuth telemetry home could not be resolved");
                        return None;
                    }
                },
            ))
        },
        &PENDING,
    );
}
fn handle_in(
    command: Command,
    transport: &impl Transport,
    enabled: &impl Fn() -> bool,
    identity: &impl Fn() -> Option<(String, PathBuf)>,
    state: &Mutex<Option<Pending>>,
) {
    if !enabled() && matches!(command, Command::Candidate(_)) {
        if let Ok(mut pending) = state.lock() {
            *pending = None;
        }
        return;
    }
    match command {
        Command::Candidate(candidate) => {
            if state.lock().map_or(true, |p| p.is_some()) {
                return;
            }
            let Some((id, dir)) = identity() else {
                return;
            };
            if std::fs::create_dir_all(&dir).is_err() {
                super::logging::warn("OAuth telemetry notice directory could not be created");
                return;
            }
            // A kernel lease is released on crash. Never unlink the lock inode.
            let key = hash(&id);
            let Some(lease) = private_file(&dir.join(format!("oauth_notice_{key}.lock"))) else {
                return;
            };
            if lease.try_lock().is_err() {
                return;
            }
            let marker = dir.join(format!("oauth_notice_{key}.displayed"));
            if !enabled() {
                return;
            }
            let check = transport.check(&id, &candidate);
            match decision(enabled(), check, notice_displayed(&marker)) {
                Decision::Upload => {
                    if enabled() {
                        transport.upload(&id, &candidate);
                    }
                }
                Decision::Notice => {
                    if let Ok(mut pending) = state.lock() {
                        *pending = Some(Pending {
                            notice: OAuthAccountNotice {
                                receipt: uuid::Uuid::new_v4().to_string(),
                            },
                            id,
                            candidate,
                            marker,
                            _lease: lease,
                            acknowledged: false,
                        });
                    }
                }
                _ => {}
            }
        }
        Command::Displayed(notice) => {
            let Ok(mut pending) = state.lock() else {
                return;
            };
            if !pending.as_ref().is_some_and(|p| p.notice == notice) {
                return;
            }
            let Some(p) = pending.take() else {
                return;
            };
            drop(pending);
            // Marker contains no identity, keyed only by the installation hash.
            if !persist_displayed(&p.marker) {
                return;
            }
            // Re-preflight after display: opt-out and server tracking may change.
            if !enabled() {
                return;
            }
            let check = transport.check(&p.id, &p.candidate);
            if decision(enabled(), check, true) == Decision::Upload && enabled() {
                transport.upload(&p.id, &p.candidate);
            }
        }
    }
}

#[cfg(test)]
mod tests;
