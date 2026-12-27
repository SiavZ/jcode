// Purpose: Track at most one pending usage-limit resume per session, with durable registration, cancellation, account-change wakeups and usage-probe waits.
// Invariants: A new resume cancels the earlier one only after its durable generation check passes, and dropping a ticket unregisters only its own entry.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets/unattended.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets/unsaved.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio_util [runtime]
use super::{Agent, ResumeState, durable};
pub(in crate::server) use durable::parked as parked_sessions;
use futures::FutureExt;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

pub(in crate::server) fn pending_state(session_id: &str) -> anyhow::Result<Option<ResumeState>> {
    match unsaved::state(session_id) {
        Some(state) => Ok(Some(state)),
        None => durable::load(session_id),
    }
}

// ---------------------------------------------------------------------------
// One pending resume per session
// ---------------------------------------------------------------------------

static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);
type PendingResume = (u64, CancellationToken, Arc<Notify>);
static PENDING: LazyLock<Mutex<HashMap<String, PendingResume>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A registered pending resume. Dropping it unregisters it (if it is still
/// the session's current one).
pub(in crate::server) struct ResumeTicket {
    session_id: String,
    id: u64,
    pub(super) token: CancellationToken,
    resume_now: Arc<Notify>,
}

/// Register the pending resume for `session_id`, cancelling any earlier one,
/// so a session never has more than one.
#[cfg(test)]
pub(in crate::server) fn register_pending_resume(session_id: &str) -> ResumeTicket {
    let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    let token = CancellationToken::new();
    let resume_now = Arc::new(Notify::new());
    let previous = PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            session_id.to_string(),
            (id, token.clone(), resume_now.clone()),
        );
    if let Some((_, previous, _)) = previous {
        crate::logging::info(&format!(
            "Usage-limit resume for {session_id} replaced an earlier pending resume"
        ));
        previous.cancel();
    }
    ResumeTicket {
        session_id: session_id.to_string(),
        id,
        token,
        resume_now,
    }
}

pub(in crate::server) fn register_durable_resume(
    state: &ResumeState,
    expected: Option<&str>,
) -> anyhow::Result<Option<ResumeTicket>> {
    let mut pending = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    // Validate the disk generation before replacing any live ticket. An old
    // restore must not cancel a newer turn even when its own CAS fails.
    if !unsaved::save_or_keep(state, expected)? {
        return Ok(None);
    }
    let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    let token = CancellationToken::new();
    let resume_now = Arc::new(Notify::new());
    if let Some((_, previous, _)) = pending.insert(
        state.session_id.clone(),
        (id, token.clone(), resume_now.clone()),
    ) {
        previous.cancel();
    }
    Ok(Some(ResumeTicket {
        session_id: state.session_id.clone(),
        id,
        token,
        resume_now,
    }))
}

pub(super) async fn register_owned_durable_resume(
    state: &ResumeState,
    expected: Option<&str>,
    publication: Option<&super::super::swarm::TurnPublication>,
) -> anyhow::Result<Option<ResumeTicket>> {
    let mut registered = None;
    let register = async {
        registered = Some(register_durable_resume(state, expected));
    };
    if let Some(publication) = publication {
        // Stop holds this same ownership lock while clearing RAM and disk.
        // If Stop wins, do not create a record; if we win, Stop sees and
        // removes our record. Dropping a rejected turn alone cannot clean it.
        if !publication.publish_start(register).await {
            return Ok(None);
        }
    } else {
        register.await;
    }
    registered.expect("accepted registration future was polled")
}

/// Cancel the pending resume for `session_id`, if any. A user message
/// supersedes the resume, and an explicit cancellation stops it.
pub fn cancel_pending_resume(session_id: &str) -> bool {
    cancel(session_id).0
}

/// [`cancel_pending_resume`] for a person's Stop. `Err`: nothing runs here any
/// more, but the disk still holds the wait, so tell them.
pub fn stop_pending_resume(session_id: &str) -> anyhow::Result<()> {
    cancel(session_id).1
}

/// Whether there was a wait, and whether the disk took its end.
fn cancel(session_id: &str) -> (bool, anyhow::Result<()>) {
    let mut pending = PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let removed = pending.remove(session_id);
    let kept = KEPT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(session_id);
    unsaved::end(session_id, kept);
    let record = if kept {
        durable::rotate(session_id)
    } else {
        durable::clear(session_id, None)
    };
    let (durable_removed, saved) = match record {
        Ok(removed) => (removed, Ok(())),
        Err(error) => {
            crate::logging::error(&format!(
                "Could not cancel durable provider wait for {session_id}: {error:#}"
            ));
            (false, Err(error))
        }
    };
    let cancelled = match removed {
        Some((_, token, _)) => {
            crate::logging::info(&format!(
                "Cancelled pending usage-limit resume for {session_id}: stopped or superseded"
            ));
            token.cancel();
            true
        }
        None => durable_removed,
    };
    (cancelled, saved)
}

/// Sessions being unloaded that nobody stopped.
static KEPT: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// While held, the first [`cancel_pending_resume`] of the session ends only the
/// runner. The record never leaves the disk, so a kill meanwhile loses nothing.
pub(in crate::server) struct KeptWait(String);

/// Hold this while unloading a session nobody stopped.
pub(in crate::server) fn keep_wait_for_next_attach(session_id: &str) -> KeptWait {
    KEPT.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(session_id.to_string());
    KeptWait(session_id.to_string())
}

impl Drop for KeptWait {
    fn drop(&mut self) {
        KEPT.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.0);
    }
}

/// A confirmed account change can retry a waiting turn before the old reset.
pub(in crate::server) fn resume_after_account_change(
    agent: &Agent,
    provider_kind: &str,
    account_label: Option<&str>,
) {
    let Some(kind) = crate::provider::AccountProviderKind::from_key(provider_kind) else {
        return;
    };
    if jcode_provider_core::parse_provider_hint(provider_kind)
        != jcode_provider_core::parse_provider_hint(&agent.provider_name())
    {
        return;
    }
    let provider = agent.provider_handle();
    let account = crate::session_accounts::account_info_with_pins(
        provider.as_ref(),
        agent.account_pins(),
        kind,
    );
    if account_label.is_some_and(|label| account.label.as_deref() != Some(label)) {
        return;
    }
    if let Some((_, _, resume_now)) = PENDING
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(agent.session_id())
    {
        resume_now.notify_one();
    }
}

/// Sessions whose cancelled retry a user message is replacing, counted per
/// guard so one message's guard cannot end another's reservation.
static REPLACING: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

/// Held from cancelling a parked retry for a user message until that message
/// has claimed its turn. Automatic turns stay refused meanwhile, as during
/// the wait, so none takes the agent first.
pub(in crate::server) struct Replacement(String);

impl Drop for Replacement {
    fn drop(&mut self) {
        let mut replacing = REPLACING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(count) = replacing.get_mut(&self.0) {
            *count -= 1;
            if *count == 0 {
                replacing.remove(&self.0);
            }
        }
    }
}

/// [`cancel_pending_resume`] for a user message that takes the turn over.
pub(in crate::server) fn cancel_pending_resume_for_replacement(
    session_id: &str,
) -> Option<Replacement> {
    *REPLACING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(session_id.to_string())
        .or_default() += 1;
    let replacement = Replacement(session_id.to_string());
    cancel_pending_resume(session_id).then_some(replacement)
}

pub(in crate::server) fn replacement_pending(session_id: &str) -> bool {
    REPLACING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(session_id)
}

pub(in crate::server) fn has_pending_resume(session_id: &str) -> bool {
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(session_id)
        || match pending_state(session_id) {
            Ok(state) => state.is_some(),
            Err(error) => {
                crate::logging::error(&format!(
                    "Could not inspect durable provider wait for {session_id}: {error:#}"
                ));
                // Corrupt/unreadable state must not allow a second turn to
                // silently replace an unaccounted-for provider wait.
                true
            }
        }
}

/// Seconds until this daemon resumes the session's parked turn. `None` when
/// nothing is parked, or the turn runs again.
pub(in crate::server) fn parked_secs(session_id: &str) -> Option<u64> {
    let pending = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    if !pending.contains_key(session_id) {
        return None;
    }
    drop(pending);
    let Ok(Some(state)) = pending_state(session_id) else {
        return None;
    };
    let left = state.resume_at - chrono::Utc::now();
    (!state.in_flight && !state.terminal).then(|| left.num_seconds().max(0) as u64)
}

/// The wait a task of this daemon holds and has not ended yet.
pub(in crate::server) fn running_wait(session_id: &str) -> Option<ResumeState> {
    let running = PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(session_id);
    match pending_state(session_id) {
        Ok(state) => state.filter(|state| running && !state.in_flight),
        // Reported when it was written or restored.
        Err(_) => None,
    }
}

mod unattended;
mod unsaved;
pub(in crate::server) use unattended::{go_on_unattended, unattended};
pub(in crate::server) use unsaved::only_in_memory;

/// The durable wait of a session no task in this daemon is running: its
/// runner died with the previous daemon.
pub(super) fn orphaned_wait(session_id: &str) -> Option<ResumeState> {
    let pending = PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if pending.contains_key(session_id) {
        return None;
    }
    pending_state(session_id).unwrap_or_else(|error| {
        crate::logging::error(&format!(
            "Could not inspect durable provider wait for {session_id}: {error:#}"
        ));
        None
    })
}

impl ResumeTicket {
    fn is_current(&self) -> bool {
        !self.token.is_cancelled()
            && PENDING
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&self.session_id)
                .is_some_and(|(id, _, _)| *id == self.id)
    }

    pub(super) async fn run_if_current<T>(
        &self,
        operation: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        if !self.is_current() {
            return None;
        }
        let result = tokio::select! {
            biased;
            _ = self.token.cancelled() => return None,
            result = operation => result,
        };
        self.is_current().then_some(result)
    }

    /// Wait out the limit, and then for whoever answers the session's tool
    /// approvals: without them the retry would only be refused. The retry also
    /// waits for a disk that takes its record.
    pub(super) async fn outwait(
        &self,
        limit: impl Future<Output = bool>,
        state: &ResumeState,
    ) -> Option<bool> {
        let wait = async {
            let (ready, ()) = tokio::join!(limit, self.save_late());
            if !ready {
                return false;
            }
            crate::tool::client_approval::host_or_person(&self.session_id).await;
            self.saved(state).await
        };
        self.run_if_current(crate::runtime_activity::wait_without_activity(wait))
            .await
    }

    /// Sleep `delay`. Returns false when the resume was cancelled or replaced.
    pub(in crate::server) async fn wait(&self, delay: Duration) -> bool {
        tokio::select! {
            _ = self.token.cancelled() => false,
            _ = self.resume_now.notified() => !self.token.is_cancelled(),
            _ = tokio::time::sleep(delay) => !self.token.is_cancelled(),
        }
    }

    pub(super) async fn wait_with_usage_checks(
        &self,
        delay: Duration,
        account: Option<(String, String)>,
        since: i64,
        margin: Duration,
    ) -> bool {
        let margin = margin.min(delay);
        // Keep the usage HTTP futures off each turn runner's stack.
        let probe = Box::pin(async {
            let Some((provider, label)) = account else {
                return std::future::pending::<()>().await;
            };
            tokio::time::sleep(margin).await;
            loop {
                if provider == "claude-code" {
                    crate::usage::refresh_usage_limit_recovery(&provider, &label).await;
                } else {
                    super::super::account_usage::refresh_for_provider_wait().await;
                }
                if crate::usage::confirmed_available_at(&provider, &label)
                    .is_some_and(|checked_at| checked_at > since)
                {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        });
        tokio::select! {
            ready = tokio::time::sleep(margin).then(|_| self.wait(delay.saturating_sub(margin))) => ready,
            _ = probe => !self.token.is_cancelled(),
        }
    }
}

impl Drop for ResumeTicket {
    fn drop(&mut self) {
        let mut pending = PENDING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if pending
            .get(&self.session_id)
            .is_some_and(|(id, _, _)| *id == self.id)
        {
            pending.remove(&self.session_id);
            unsaved::end(&self.session_id, false);
        }
    }
}

#[cfg(test)]
struct ResumeWaitTestGate {
    reached: tokio::sync::oneshot::Sender<()>,
    release: tokio::sync::oneshot::Receiver<()>,
}

#[cfg(test)]
static RESUME_WAIT_TEST_GATES: LazyLock<Mutex<HashMap<String, ResumeWaitTestGate>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Pause exactly after the timer wakes and before the agent is reacquired.
#[cfg(test)]
pub(in crate::server) fn gate_next_resume_wait_for_test(
    session_id: &str,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    let (reached_tx, reached_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let previous = RESUME_WAIT_TEST_GATES.lock().unwrap().insert(
        session_id.to_string(),
        ResumeWaitTestGate {
            reached: reached_tx,
            release: release_rx,
        },
    );
    assert!(previous.is_none(), "only one test gate per session");
    (reached_rx, release_tx)
}

#[cfg(test)]
pub(super) async fn pause_after_resume_wait_for_test(session_id: &str) {
    let gate = RESUME_WAIT_TEST_GATES.lock().unwrap().remove(session_id);
    if let Some(gate) = gate {
        let _ = gate.reached.send(());
        let _ = gate.release.await;
    }
}
