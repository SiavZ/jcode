//! Resume server-initiated turns that stopped on a subscription usage limit.
//!
//! Scheduled tasks, swarm worker turns, DM wakes and reload continuations run
//! without a client that could hold and resend the turn. When the provider
//! reports that the account's usage limit resets later (the Anthropic runtime
//! fails fast when the reset is more than two minutes away), the turn is not
//! broken: it has to wait for the reset. This module decides whether and when
//! to resume, and keeps at most one pending resume per session.
//!
//! Policy (shared with `jcode_provider_core::usage_limit_resume`):
//! - Resume at the reported reset plus 5-30 s of jitter, or when the account
//!   changes, or a fresh usage probe confirms headroom before that reset.
//!   With several resets (multi-account), the earliest wins.
//! - A reset in the past waits 60 s, an unknown reset waits 15 min. Never zero.
//! - At most [`MAX_USAGE_LIMIT_RESUMES`](jcode_provider_core::usage_limit_resume::MAX_USAGE_LIMIT_RESUMES)
//!   resumes per turn, then the turn fails.
//! - A user message or cancellation request cancels its pending resume.
//!
//! A provider overload (HTTP 5xx, 529, "temporarily unavailable") that
//! outlasts the runtime's own retries is resumed the same way, on the TUI's
//! schedule of 15, 30, 60 and 120 s, at most [`MAX_OVERLOAD_RESUMES`] times.

use super::live_turn::LiveTurnSwarmContext;
use crate::agent::Agent;
use crate::protocol::ServerEvent;
use futures::future::BoxFuture;
use std::sync::Arc;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, mpsc};

mod driver;
mod policy;
mod tickets;
#[cfg(test)]
use chrono::Utc;
#[cfg(test)]
pub(super) use driver::no_wait_hook;
pub(super) use driver::{OnUsageLimitWait, ResumeOutcome};
use driver::{clear_current_wait, resume_turn_after_usage_limit_inner};
#[cfg(test)]
use driver::{decide_with_budgets, restored_decision};
pub(super) use policy::*;
#[cfg(test)]
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
pub(super) use tickets::*;

#[path = "usage_limit_resume_state.rs"]
mod durable;
pub(super) use durable::ResumeState;

pub(super) fn recovery_account(agent: &Agent) -> Option<(String, String)> {
    let kind = crate::provider::AccountProviderKind::from_key(&agent.provider_name())?;
    let provider = agent.provider_handle();
    if kind != crate::provider::AccountProviderKind::ClaudeCode
        && !matches!(
            provider.active_resolved_credential(),
            Some(jcode_provider_core::ResolvedCredential::Oauth)
        )
        && provider.credential_mode() != jcode_provider_core::CredentialMode::OAuth
    {
        return None;
    }
    let account = crate::session_accounts::account_info_with_pins(
        provider.as_ref(),
        agent.account_pins(),
        kind,
    );
    Some((kind.key().to_string(), account.label?))
}

/// Drive a server-initiated turn that failed with `error` through the
/// usage-limit policy: wait for the reset (member shown as `rate_limited`,
/// clients told when the server resumes), continue the turn from the stored
/// transcript, and repeat until it completes, fails otherwise, or spends
/// [`MAX_USAGE_LIMIT_RESUMES`](jcode_provider_core::usage_limit_resume::MAX_USAGE_LIMIT_RESUMES). `held` is the caller's reservation of the
/// agent; it is released while waiting so the user can use the session.
#[allow(clippy::too_many_arguments)]
pub(super) async fn resume_turn_after_usage_limit_with_publication(
    agent: Arc<AsyncMutex<Agent>>,
    held: Option<OwnedMutexGuard<Agent>>,
    session_id: &str,
    error: anyhow::Error,
    system_reminder: Option<String>,
    event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm: &LiveTurnSwarmContext,
    on_wait: OnUsageLimitWait<'_>,
    publication: Option<&super::swarm::TurnPublication>,
    turn_lease: Option<&crate::agent::TurnLease>,
) -> ResumeOutcome {
    let generation = uuid::Uuid::new_v4().to_string();
    let resume = resume_turn_after_usage_limit_inner(
        agent,
        held,
        session_id,
        error,
        system_reminder,
        event_tx,
        swarm,
        on_wait,
        publication,
        None,
        generation.clone(),
        turn_lease,
    );
    let outcome = match publication {
        Some(publication) => tokio::select! {
            biased;
            _ = publication.cancelled.cancelled() => ResumeOutcome::Superseded,
            outcome = resume => outcome,
        },
        None => resume.await,
    };
    cleanup_superseded_wait(session_id, &generation, outcome)
}

/// Restore a persisted wait without appending a synthetic user message.
/// The original absolute deadline and both retry budgets remain authoritative.
#[allow(clippy::too_many_arguments)]
pub(super) async fn restore_turn_after_provider_wait(
    agent: Arc<AsyncMutex<Agent>>,
    held: Option<OwnedMutexGuard<Agent>>,
    state: ResumeState,
    event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm: &LiveTurnSwarmContext,
    on_wait: OnUsageLimitWait<'_>,
    publication: Option<&super::swarm::TurnPublication>,
    turn_lease: Option<&crate::agent::TurnLease>,
) -> ResumeOutcome {
    let session_id = state.session_id.clone();
    let generation = state.generation.clone();
    let reminder = state.system_reminder.clone();
    let resume = resume_turn_after_usage_limit_inner(
        agent,
        held,
        &session_id,
        anyhow::anyhow!("Restoring pending provider wait"),
        reminder,
        event_tx,
        swarm,
        on_wait,
        publication,
        Some(state),
        generation.clone(),
        turn_lease,
    );
    let outcome = match publication {
        Some(publication) => tokio::select! {
            biased;
            _ = publication.cancelled.cancelled() => ResumeOutcome::Superseded,
            outcome = resume => outcome,
        },
        None => resume.await,
    };
    cleanup_superseded_wait(&session_id, &generation, outcome)
}

fn cleanup_superseded_wait(
    session_id: &str,
    generation: &str,
    outcome: ResumeOutcome,
) -> ResumeOutcome {
    // Ownership loss is an explicit terminal outcome, unlike dropping a
    // daemon task during reload. A newer generation may already be waiting:
    // CAS cleanup must never remove or cancel that successor's disk record.
    if matches!(&outcome, ResumeOutcome::Superseded)
        && let Err(error) = clear_current_wait(session_id, generation)
    {
        crate::logging::error(&format!(
            "Could not clear superseded provider wait for {session_id}: {error:#}"
        ));
    }
    outcome
}

#[cfg(test)]
#[path = "usage_limit_resume_unit_tests.rs"]
mod tests;
