// Purpose: Coordinate push eligibility, cancellation, repeat suppression, device backoff and origin labels.
// Invariants: Only the current pending error can complete and cancellation stays scoped to its session.
// Outbound module/file tree:
// crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-app-core/src/mobile_push/delivery.rs
// ├── crates/jcode-app-core/src/mobile_push/payload.rs
// ├── crates/jcode-app-core/src/mobile_push_http_tests.rs
// ├── crates/jcode-app-core/src/mobile_push_summary.rs
// ├── crates/jcode-app-core/src/mobile_push_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/agents_status/worker.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/mobile_push/delivery.rs
// ├── crates/jcode-app-core/src/mobile_push/payload.rs
// ├── crates/jcode-app-core/src/mobile_push_http_tests.rs
// ├── crates/jcode-app-core/src/mobile_push_tests.rs
// ├── crates/jcode-app-core/src/server/background_wake.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/server/state/control.rs
// └── crates/jcode-tui/src/tui/app/commands_cloud/execution.rs
//! Fire-and-forget mobile push notifications through the Jcode API.
//!
//! Contract: `~/jcode-mobile/docs/PUSH.md`. The server POSTs
//! `{base}/push/send` with the account API key; the API Worker fans out to
//! APNs. Sends never block or fail a turn.

use crate::subscription_catalog::{
    DEFAULT_JCODE_API_BASE, JCODE_API_BASE_ENV, JCODE_API_KEY_ENV, JCODE_ENV_FILE,
};
use jcode_core::notification;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Finished turns shorter than this do not push (user is likely watching).
pub const MIN_TURN_DURATION_FOR_PUSH: Duration = Duration::from_secs(20);
/// Back-off after the API reports no registered devices.
pub const NO_DEVICES_SUPPRESS: Duration = Duration::from_secs(10 * 60);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
// Allow the TUI's three-second automatic failover countdown to restart work.
const ERROR_PUSH_GRACE: Duration = Duration::from_secs(10);
static PENDING_ERRORS: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);

fn queue_pending_error(session_id: &str) -> Arc<AtomicBool> {
    let token = Arc::new(AtomicBool::new(false));
    if let Ok(mut pending) = PENDING_ERRORS.lock()
        && let Some(previous) = pending
            .get_or_insert_with(HashMap::new)
            .insert(session_id.to_owned(), token.clone())
    {
        previous.store(true, Ordering::Release);
    }
    token
}

fn finish_pending_error(session_id: &str, token: &Arc<AtomicBool>) -> bool {
    if let Ok(mut pending) = PENDING_ERRORS.lock()
        && let Some(map) = pending.as_mut()
        && map
            .get(session_id)
            .is_some_and(|current| Arc::ptr_eq(current, token))
    {
        map.remove(session_id);
    }
    !token.load(Ordering::Acquire)
}

fn cancel_pending_error(session_id: &str) {
    if let Ok(mut pending) = PENDING_ERRORS.lock()
        && let Some(token) = pending.as_mut().and_then(|map| map.remove(session_id))
    {
        token.store(true, Ordering::Release);
    }
}

pub const OPT_OUT_ENV: &str = "JCODE_MOBILE_PUSH";

const CLOUD_ORIGIN: &str = "Cloud";

const LABEL_MAX_CHARS: usize = 24;

/// `Cloud` on a managed Jcode Cloud machine, otherwise this machine's name.
pub(crate) fn origin_label() -> &'static str {
    static LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LABEL.get_or_init(|| {
        if crate::mobile_runner::is_cloud_machine() {
            return CLOUD_ORIGIN.to_string();
        }
        let read = |path: &str| match std::fs::read_to_string(path) {
            Ok(value) => Some(value),
            Err(error) => {
                crate::logging::info(&format!("Machine label source {path} unavailable: {error}"));
                None
            }
        };
        machine_label(
            read("/sys/devices/virtual/dmi/id/product_name").as_deref(),
            match jcode_env::var("HOSTNAME") {
                Ok(hostname) => Some(hostname),
                Err(std::env::VarError::NotPresent) => None,
                Err(error) => {
                    crate::logging::warn(&format!("Invalid HOSTNAME for machine label: {error}"));
                    None
                }
            }
            .or_else(|| read("/etc/hostname"))
            .as_deref(),
        )
    })
}

/// Short human name for a machine: the hardware model without its SKU code
/// (`XPS 14 DA14260` reads as `XPS 14`), else the hostname, else `Local`.
fn machine_label(product_name: Option<&str>, host_name: Option<&str>) -> String {
    // SKU codes mix letters and digits in one long token; model words do not.
    let is_sku = |token: &str| {
        token.chars().count() >= 5
            && token.chars().any(|c| c.is_ascii_digit())
            && token.chars().any(|c| c.is_alphabetic())
    };
    let placeholder = |name: &str| {
        let lower = name.to_ascii_lowercase();
        [
            "system product name",
            "to be filled",
            "default string",
            "virtual machine",
            "standard pc",
            "not specified",
        ]
        .iter()
        .any(|p| lower.contains(p))
    };
    let model = product_name
        .map(|name| {
            name.split_whitespace()
                .filter(|token| !is_sku(token))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|name| !name.is_empty() && !placeholder(name));
    let host = host_name
        .map(|host| host.trim().split('.').next().unwrap_or("").to_string())
        .filter(|host| !host.is_empty() && host != "localhost");
    truncate_chars(
        &model.or(host).unwrap_or_else(|| "Local".to_string()),
        LABEL_MAX_CHARS,
    )
}

#[path = "mobile_push_summary.rs"]
mod mobile_push_summary;
use mobile_push_summary::*;

/// Tracks the "no devices" back-off window.
#[derive(Debug, Default)]
pub struct Suppression {
    until: Option<Instant>,
}

impl Suppression {
    pub fn is_suppressed(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }

    pub fn record_reply(&mut self, devices: Option<u64>, now: Instant) {
        self.until = match devices {
            Some(0) => Some(now + NO_DEVICES_SUPPRESS),
            _ => None,
        };
    }
}

/// How long an identical error for the same session stays quiet.
const REPEAT_ERROR_QUIET: Duration = Duration::from_secs(10 * 60);

/// Remembers the last error pushed per session so a retry loop that keeps
/// failing the same way notifies once, not on every attempt.
#[derive(Debug, Default)]
pub struct RepeatGuard {
    last: std::collections::HashMap<String, (String, Instant)>,
}

impl RepeatGuard {
    /// True when this exact error was already pushed for the session inside
    /// the quiet window. Otherwise records it and returns false.
    pub fn is_repeat(&mut self, session_id: &str, body: &str, now: Instant) -> bool {
        self.last
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < REPEAT_ERROR_QUIET);
        match self.last.get(session_id) {
            Some((last, _)) if last == body => true,
            _ => {
                self.last
                    .insert(session_id.to_string(), (body.to_string(), now));
                false
            }
        }
    }

    /// Any other notification for the session ends the quiet window.
    pub fn clear(&mut self, session_id: &str) {
        self.last.remove(session_id);
    }
}

static REPEAT_ERRORS: std::sync::LazyLock<Mutex<RepeatGuard>> =
    std::sync::LazyLock::new(|| Mutex::new(RepeatGuard::default()));

static SUPPRESSION: Mutex<Suppression> = Mutex::new(Suppression { until: None });

/// True while the API recently reported no registered devices.
pub(crate) fn devices_suppressed() -> bool {
    SUPPRESSION
        .lock()
        .map(|s| s.is_suppressed(Instant::now()))
        .unwrap_or(false)
}

fn env_opted_out(value: Option<&str>) -> bool {
    matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "false" | "off" | "no")
    )
}

pub(crate) fn enabled() -> bool {
    let opt_out = match jcode_env::var(OPT_OUT_ENV) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => {
            crate::logging::warn(&format!("invalid mobile push opt-out setting: {error}"));
            return false;
        }
    };
    if env_opted_out(opt_out.as_deref()) {
        return false;
    }
    crate::config::config().server.mobile_push != Some(false)
}

pub(crate) fn credentials() -> Option<(String, String)> {
    let key = crate::provider_catalog::load_api_key_from_env_or_config(
        JCODE_API_KEY_ENV,
        JCODE_ENV_FILE,
    )?;
    let base = crate::provider_catalog::load_env_value_from_env_or_config(
        JCODE_API_BASE_ENV,
        JCODE_ENV_FILE,
    )
    .filter(|b| !b.trim().is_empty())
    .unwrap_or_else(|| DEFAULT_JCODE_API_BASE.to_string());
    Some((key, base.trim().trim_end_matches('/').to_string()))
}

/// Threshold for sessions a `jcode-ios` client attached to: push every turn.
pub const MIN_TURN_DURATION_FOR_IOS_SESSION: Duration = Duration::ZERO;
pub const IOS_CLIENT_PREFIX: &str = "jcode-ios";

static IOS_SESSIONS: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static CANCELLED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn set_insert(set: &Mutex<Option<HashSet<String>>>, id: &str) {
    if let Ok(mut g) = set.lock() {
        g.get_or_insert_with(HashSet::new).insert(id.to_string());
    }
}

fn set_remove(set: &Mutex<Option<HashSet<String>>>, id: &str) -> bool {
    let mut guard = set.lock().unwrap_or_else(|error| {
        crate::logging::warn("recovering poisoned mobile push session state");
        error.into_inner()
    });
    guard.as_mut().is_some_and(|sessions| sessions.remove(id))
}

/// Record that a client named `client_name` attached to `session_id`.
pub fn note_client_attached(session_id: &str, client_name: &str) {
    if client_name.starts_with(IOS_CLIENT_PREFIX) {
        set_insert(&IOS_SESSIONS, session_id);
    }
}

fn is_ios_session(session_id: &str) -> bool {
    let guard = IOS_SESSIONS.lock().unwrap_or_else(|error| {
        crate::logging::warn("recovering poisoned mobile push iOS session state");
        error.into_inner()
    });
    guard
        .as_ref()
        .is_some_and(|sessions| sessions.contains(session_id))
}

/// A user cancel was requested; the ending turn must not push.
pub fn mark_cancelled(session_id: &str) {
    cancel_pending_error(session_id);
    set_insert(&CANCELLED, session_id);
}

pub fn clear_cancelled(session_id: &str) {
    cancel_pending_error(session_id);
    set_remove(&CANCELLED, session_id);
}

/// Consume the cancel marker for a finished turn.
pub fn take_cancelled(session_id: &str) -> bool {
    set_remove(&CANCELLED, session_id)
}

fn threshold_for(ios_session: bool) -> Duration {
    if ios_session {
        MIN_TURN_DURATION_FOR_IOS_SESSION
    } else {
        MIN_TURN_DURATION_FOR_PUSH
    }
}

/// Whether a finished turn of this session and duration should push.
pub fn should_push_turn_done(session_id: &str, elapsed: Duration) -> bool {
    elapsed >= threshold_for(is_ios_session(session_id))
}

mod delivery;
mod payload;
#[cfg(test)]
use delivery::{SendReply, send, send_mobile_resume};
pub(crate) use delivery::{TurnDetails, notify_turn, turn_prompt};
pub use delivery::{note_skipped, notify, request_mobile_resume};
#[cfg(test)]
use payload::{BODY_MAX_CHARS, repo_label};
pub use payload::{PushKind, PushLabels, PushPayload, build_payload, build_payload_with};

#[cfg(test)]
#[path = "mobile_push_http_tests.rs"]
mod http_tests;

#[cfg(test)]
#[path = "mobile_push_tests.rs"]
mod tests;
