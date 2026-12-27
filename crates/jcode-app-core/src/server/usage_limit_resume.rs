// Purpose: Identify the account eligible for early recovery and expose the server turn resume API.
// Invariants: Use the active provider and session pins and exclude non-OAuth credentials outside the Claude Code route.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/policy.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_unit_tests.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_tests.rs
// ├── crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_cancel_resume_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_turns.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_wake_tests.rs
// ├── crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/client_turn_controls.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_part_01_tests.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_restore_tests.rs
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
use crate::message::{ContentBlock, Role};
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
use driver::resume_turn_after_usage_limit_inner;
pub(super) use driver::{OnUsageLimitWait, ResumeOutcome};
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
pub use tickets::{cancel_pending_resume, stop_pending_resume};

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

/// An agent that runs its own tools without reporting them opened a stream in
/// this turn. Sending the request again could run those tools twice.
fn hidden_agent_ran(agent: &Agent, lease: Option<&crate::agent::TurnLease>) -> bool {
    let provider = agent.provider_handle();
    provider.owns_agent_loop()
        && !provider.relays_remote_agent_activity()
        && lease.is_none_or(|lease| lease.ran_tools.load(std::sync::atomic::Ordering::Relaxed))
}

fn clear_current_wait(session_id: &str, generation: &str) -> anyhow::Result<bool> {
    durable::clear(session_id, Some(generation))
        .map_err(|error| error.context("Could not clear durable provider wait"))
}

/// A wait of a turn that did work which the input it would send again does not
/// tell of. An older record says only that some tool ran in the turn: its
/// headless worker goes on only from a saved tool result.
fn parked_after_unsaved_work(agent: &Agent, state: &ResumeState) -> bool {
    if let Some(open) = &state.open_calls {
        return !open.is_empty();
    }
    state.ran_tools == Some(true)
        && !agent
            .messages()
            .iter()
            .rev()
            .take_while(|message| message.role == Role::User)
            .flat_map(|message| &message.content)
            .any(|block| matches!(block, ContentBlock::ToolResult { .. }))
}

/// Identifies the transcript a wait parks on.
fn transcript_mark(agent: &Agent) -> Option<(usize, String)> {
    Some((agent.message_count(), agent.messages().last()?.id.clone()))
}

/// How long past its reset a wait that lost its runner still resumes.
const ATTACH_RESTORE_MAX_OVERDUE_SECS: i64 = 24 * 3600;

/// The wait a client's cold attach resumes for `agent`, when its runner died
/// with the previous daemon. Only a wait proven parked on this exact
/// transcript retries. Any other comes back `in_flight`, to be reported.
pub(super) fn wait_to_restore_on_attach(agent: &Agent) -> Option<ResumeState> {
    let mut state = orphaned_wait(agent.session_id())?;
    state.margin = jcode_provider_core::usage_limit_resume::PAST_RESET_RESUME_DELAY;
    match attach_restorable(state.clone(), transcript_mark(agent), agent) {
        Ok(state) => Some(state),
        Err(reason) => {
            crate::logging::warn(&format!(
                "Not resuming the parked provider wait of {} on reattach: {reason}",
                agent.session_id()
            ));
            state.in_flight = true;
            Some(state)
        }
    }
}

fn attach_restorable(
    state: ResumeState,
    transcript: Option<(usize, String)>,
    agent: &Agent,
) -> Result<ResumeState, &'static str> {
    if state.in_flight {
        // The request may have run tools: not a parked wait any more.
        return Err("a provider request was in flight");
    }
    if state.transcript.is_none() || state.transcript != transcript {
        return Err("the record is not bound to this transcript");
    }
    if (chrono::Utc::now() - state.resume_at).num_seconds() > ATTACH_RESTORE_MAX_OVERDUE_SECS {
        return Err("its reset passed too long ago");
    }
    // A message that joined this turn may follow the tools it already ran.
    let tool = |b: &ContentBlock| matches!(b, ContentBlock::ToolUse { .. });
    let reply = agent.messages().iter().rfind(|m| m.role == Role::Assistant);
    let acted = reply.is_some_and(|m| m.content.iter().any(tool));
    if state.ran_tools.unwrap_or(acted) || agent.last_message_role() != Some(Role::User) {
        return Err("the turn already ran tools or answered");
    }
    Ok(state)
}

/// Finish what a cold attach of `session_id` started, once its client joined.
pub(super) async fn resume_after_attach(
    session_id: String,
    agent: std::sync::Weak<AsyncMutex<Agent>>,
    swarm: LiveTurnSwarmContext,
) {
    // Owns nothing while waiting: a client that left must be able to attach again.
    swarm.joined(&session_id).await;
    let Some(agent) = agent.upgrade() else {
        return;
    };
    // A wait the previous daemon parked has no runner here, and
    // its record refuses every automatic turn below.
    restore_parked_wait_on_attach(&session_id, &agent, swarm.clone()).await;
    // A completion that found the agent locked by the history
    // send or the persist is queued with no turn to drain it.
    super::live_turn::run_stranded_background_completions(session_id, agent, swarm).await;
}

/// A client cold-attached a session whose provider wait lost its runner with
/// the previous daemon. Resume the wait it provably parked, once, through the
/// machinery headless recovery uses; leave any other record as it was.
pub(super) async fn restore_parked_wait_on_attach(
    session_id: &str,
    agent: &Arc<AsyncMutex<Agent>>,
    swarm: LiveTurnSwarmContext,
) -> bool {
    // A turn that already runs holds this lock, and has replaced the wait.
    let held = Arc::clone(agent).lock_owned().await;
    let Some(state) = wait_to_restore_on_attach(&held) else {
        return false;
    };
    let wanted = swarm
        .members
        .read()
        .await
        .get(session_id)
        .is_none_or(|member| {
            !member.is_headless
                && !matches!(
                    member.status.as_str(),
                    "stopped" | "completed" | "done" | "suspended" | "paused"
                )
        });
    if !wanted {
        return false;
    }
    // Claim before opening a publication: a new publication supersedes the
    // session's current one, and a turn that owns the agent must keep it.
    let Ok(turn_lease) = held.claim_server_turn() else {
        return false;
    };
    let resumes = !state.in_flight;
    let publication = super::swarm::begin_turn_publication(session_id).await;
    let restored = super::headless_recovery::spawn_leased_wait_restore(
        session_id,
        held,
        state,
        swarm,
        publication,
        turn_lease,
    );
    // The restored wait is the continuation: a client must not be offered a second one.
    if restored
        && resumes
        && let Err(error) = super::reload_recovery::recovery_turns::retire(
            session_id,
            "parked_wait_restored",
            |_| true,
        )
    {
        crate::logging::warn(&format!(
            "Failed to retire the reload intent of {session_id}: {error:#}"
        ));
    }
    restored
}

mod turn;
pub(super) use turn::{
    restore_turn_after_provider_wait, resume_turn_after_usage_limit_with_publication,
};

#[cfg(test)]
#[path = "usage_limit_resume_unit_tests.rs"]
mod tests;
