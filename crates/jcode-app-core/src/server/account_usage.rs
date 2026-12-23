// Purpose: Coalesce OAuth usage probes and publish safe snapshots to clients, mobile presence and startup readers.
// Invariants: Respect endpoint backoff, distinguish failed probes from exhausted accounts and never block mobile presence on a fetch.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/account_usage/runtime_reply.rs
// ├── crates/jcode-app-core/src/server/account_usage/tests.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_runner_usage.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/cli_usage.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_usage/tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_provider.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/runtime_usage.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/lightweight_messaging.rs
// ├── crates/jcode-app-core/src/server/mobile_local.rs
// ├── crates/jcode-app-core/src/server/provider_control/accounts.rs
// ├── crates/jcode-app-core/src/server/provider_control/auth_change.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
//! Daemon-owned OAuth usage polling, shared by every connected client.
//! The agent/session lock and the socket reader are never held during probes.
use crate::mobile_runner::LiveAccountUsage;
use crate::protocol::{AccountUsageSnapshot, ServerEvent};
use std::future::Future;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, mpsc};

// Re-enumerate accounts promptly. Individual endpoint caches own their five
// minute freshness and fifteen minute 429 backoff, independently per account.
const REFRESH: Duration = Duration::from_secs(30);
const WORKER_BACKOFF: Duration = Duration::from_secs(300);
// The TUI polls every five minutes while unfocused. A headless daemon must
// not keep publishing accounts indefinitely after the last client goes away.
const MOBILE_MAX_AGE: Duration = Duration::from_secs(300);

#[derive(Clone, Default)]
struct Snapshot {
    anthropic: Vec<AccountUsageSnapshot>,
    openai: Vec<AccountUsageSnapshot>,
}

#[derive(Default)]
struct State {
    snapshot: Snapshot,
    next_fetch: Option<Instant>,
    sample: Option<(Instant, u64)>,
}

impl State {
    fn due(&self, now: Instant) -> bool {
        self.next_fetch.is_none_or(|deadline| now >= deadline)
    }
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static STARTUP_PUBLISHER: OnceLock<crate::usage::AccountUsageStartupPublisher> = OnceLock::new();

/// Bind publication to the real listener generation. This only captures local
/// socket metadata; it neither probes endpoints nor waits for the usage worker.
pub(super) fn initialize_startup_snapshot(socket: &std::path::Path, instance_id: &str) {
    if let Some(publisher) = crate::usage::AccountUsageStartupPublisher::new(socket, instance_id) {
        let _ = STARTUP_PUBLISHER.set(publisher);
    }
}

async fn publish_startup_snapshot(snapshot: &Snapshot) {
    let Some(publisher) = STARTUP_PUBLISHER.get().cloned() else {
        return;
    };
    let snapshot = snapshot.clone();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        if let Err(error) = publisher.publish(&snapshot.anthropic, &snapshot.openai) {
            crate::logging::warn(&format!("Could not publish startup account usage: {error}"));
        }
    })
    .await
    {
        crate::logging::warn(&format!(
            "Startup account usage publisher task failed: {error}"
        ));
    }
}

/// Queue an asynchronous response. The shared mutex covers the entire worker,
/// so simultaneous clients coalesce into one fetch and errors get a retry floor.
pub(super) fn request(id: u64, tx: mpsc::UnboundedSender<ServerEvent>) {
    request_with_refresh(id, tx, false);
}

/// Provider waits keep polling even when no TUI is attached.
pub(super) async fn refresh_for_provider_wait() {
    snapshot_with(STATE.get_or_init(Mutex::default), fetch, false).await;
}

pub(super) fn request_for_session(
    id: u64,
    tx: mpsc::UnboundedSender<ServerEvent>,
    agent: &std::sync::Arc<Mutex<crate::agent::Agent>>,
    recovery: bool,
) {
    if !recovery {
        request(id, tx);
        return;
    }
    let instance = agent
        .try_lock()
        .ok()
        .and_then(|agent| super::usage_limit_resume::recovery_account(&agent))
        .filter(|(provider, _)| provider == "claude-code");
    tokio::spawn(async move {
        if let Some((provider, label)) = instance {
            crate::usage::refresh_usage_limit_recovery(&provider, &label).await;
        }
        request(id, tx);
    });
}

/// Re-enumerate freshly saved credentials without clearing endpoint caches or
/// provider Retry-After deadlines. Publish directly so the login's client does
/// not have to wait for its next periodic usage poll.
pub(super) fn request_after_auth_change(id: u64, tx: mpsc::UnboundedSender<ServerEvent>) {
    request_with_refresh(id, tx, true);
}

/// Force a daemon-side account usage refresh and startup-snapshot update when
/// usage changed without a direct client `AccountUsage` request (e.g. an SSH
/// remote banked reset).
pub(super) fn refresh_in_background() {
    tokio::spawn(async move {
        snapshot_with(STATE.get_or_init(Mutex::default), fetch, true).await;
    });
}

/// Current account-router usage as structured runtime command data.
pub(super) async fn runtime_snapshot() -> (Vec<AccountUsageSnapshot>, Vec<AccountUsageSnapshot>) {
    let snapshot = snapshot_with(STATE.get_or_init(Mutex::default), fetch, false).await;
    (snapshot.anthropic, snapshot.openai)
}

mod runtime_reply;
pub(super) use runtime_reply::request_runtime_usage;

#[cfg(test)]
pub(super) async fn with_runtime_snapshot_blocked_for_test<T>(
    future: impl Future<Output = T>,
) -> T {
    let _hold = STATE.get_or_init(Mutex::default).lock().await;
    future.await
}

/// Unlike runtime_snapshot, presence never starts a fetch or queues behind
/// one. The worker holds its lock throughout OAuth refresh and network I/O.
pub(super) fn cached_mobile_usage() -> LiveAccountUsage {
    mobile_usage_from(STATE.get())
}

fn mobile_usage_from(state: Option<&Mutex<State>>) -> LiveAccountUsage {
    let generation = crate::auth::auth_status_generation();
    let guard = match state.map(Mutex::try_lock) {
        Some(Ok(guard)) => Some(guard),
        // Never wait for a refresh in the presence path.
        Some(Err(_)) | None => None,
    };
    let snapshot = guard.as_ref().filter(|state| {
        state
            .sample
            .is_some_and(|(when, auth)| auth == generation && when.elapsed() < MOBILE_MAX_AGE)
    });
    let usage = match snapshot {
        Some(state) => {
            LiveAccountUsage::from_cached(&state.snapshot.anthropic, &state.snapshot.openai)
        }
        None => LiveAccountUsage::from_cached(&[], &[]),
    };
    if generation != crate::auth::auth_status_generation() {
        return LiveAccountUsage::default();
    }
    usage
}

fn request_with_refresh(id: u64, tx: mpsc::UnboundedSender<ServerEvent>, force: bool) {
    tokio::spawn(async move {
        let snapshot = snapshot_with(STATE.get_or_init(Mutex::default), fetch, force).await;
        let _ = tx.send(ServerEvent::AccountUsage {
            id,
            anthropic: snapshot.anthropic,
            openai: snapshot.openai,
            recoveries: crate::usage::confirmed_available_accounts(),
            // In-memory, so read on every request rather than cached with the poll.
            cli_accounts: jcode_provider_core::cli_usage::cli_account_usage(),
        });
    });
}

async fn snapshot_with<F, Fut>(state: &Mutex<State>, fetch: F, force: bool) -> Snapshot
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Snapshot>,
{
    let mut state = state.lock().await;
    if force || state.due(Instant::now()) {
        // A logout during the fetch invalidates the result for presence too.
        let generation = crate::auth::auth_status_generation();
        match tokio::time::timeout(Duration::from_secs(120), fetch()).await {
            Ok(snapshot) => {
                state.snapshot = snapshot;
                let now = Instant::now();
                state.sample = Some((now, generation));
                state.next_fetch = Some(now + REFRESH);
            }
            Err(error) => {
                crate::logging::warn(&format!("Account usage worker failed: {error}"));
                state.next_fetch = Some(Instant::now() + WORKER_BACKOFF);
                // A worker failure is unknown usage, never an old quota presented as fresh.
                state.snapshot = Snapshot::default();
                state.sample = None;
            }
        }
        publish_startup_snapshot(&state.snapshot).await;
    }
    state.snapshot.clone()
}

async fn fetch() -> Snapshot {
    use crate::usage::MultiAccountProviderKind;
    let (anthropic, openai) = tokio::join!(
        crate::usage::fetch_oauth_account_usage(MultiAccountProviderKind::Anthropic),
        crate::usage::fetch_oauth_account_usage(MultiAccountProviderKind::OpenAI),
    );
    Snapshot {
        anthropic: anthropic
            .into_iter()
            .map(|value| {
                with_banked(
                    wire_snapshot(value, true),
                    MultiAccountProviderKind::Anthropic,
                )
            })
            .collect(),
        openai: openai
            .into_iter()
            .map(|value| {
                with_banked(
                    wire_snapshot(value, false),
                    MultiAccountProviderKind::OpenAI,
                )
            })
            .collect(),
    }
}

fn with_banked(
    mut snapshot: AccountUsageSnapshot,
    provider: crate::usage::MultiAccountProviderKind,
) -> AccountUsageSnapshot {
    if let Some(banked) = crate::usage::cached_account_banked_resets(provider, &snapshot.label) {
        snapshot.banked_resets = Some(banked.available);
        snapshot.banked_expires_at = banked.expires_at;
        snapshot.banked_next_at = banked.next_available_at;
    }
    snapshot
}

fn wire_snapshot(
    value: crate::usage::AccountUsageSnapshot,
    preserve_last_known: bool,
) -> AccountUsageSnapshot {
    let error = value.error.map(|error| {
        let lower = error.to_ascii_lowercase();
        if lower.contains("429")
            || lower.contains("rate limit")
            || lower.contains("too many requests")
        {
            match crate::usage::usage_error_retry_at(&error) {
                Some(at) => format!("Couldn't fetch usage (429: lookup throttled) (retry at {at})"),
                None => "Couldn't fetch usage (429: lookup throttled)".to_string(),
            }
        } else if lower.contains("401") || lower.contains("unauthorized") {
            "Usage authentication failed (401)".to_string()
        } else {
            "Usage unavailable".to_string()
        }
    });
    let failed = error.is_some();
    AccountUsageSnapshot {
        additional_windows: if !failed || preserve_last_known {
            value.additional_windows
        } else {
            Vec::new()
        },
        label: value.label,
        email: value.email,
        exhausted: !failed && value.exhausted,
        primary_label: value.primary_label,
        // Failed snapshots may carry vetted last-known limits for display only.
        // The error remains authoritative for routing and exhaustion.
        five_hour_ratio: (!failed || preserve_last_known)
            .then_some(value.five_hour_ratio)
            .flatten(),
        secondary_label: value.secondary_label,
        five_hour_resets_at: (!failed || preserve_last_known)
            .then_some(value.five_hour_resets_at)
            .flatten(),
        seven_day_resets_at: (!failed || preserve_last_known)
            .then_some(value.seven_day_resets_at)
            .flatten(),
        seven_day_ratio: (!failed || preserve_last_known)
            .then_some(value.seven_day_ratio)
            .flatten(),
        resets_at: value.resets_at,
        // Raw endpoint failures can contain request diagnostics. Only send a safe status.
        error,
        banked_resets: None,
        banked_expires_at: None,
        banked_next_at: None,
    }
}

#[cfg(test)]
mod tests;
