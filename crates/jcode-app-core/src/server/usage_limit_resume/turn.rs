// Purpose: Drive fresh or restored turns under the current publication and clean up superseded waits.
// Invariants: Keep the restored deadline and generation and restrict terminal cleanup to the generation that lost ownership.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_race_tests.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_restore_tests.rs
use super::*;

/// Drive a server-initiated turn that failed with `error` through the
/// usage-limit policy: wait for the reset (member shown as `rate_limited`,
/// clients told when the server resumes), continue the turn from the stored
/// transcript, and repeat until it completes, fails otherwise, or spends
/// [`MAX_USAGE_LIMIT_RESUMES`](jcode_provider_core::usage_limit_resume::MAX_USAGE_LIMIT_RESUMES). `held` is the caller's reservation of the
/// agent; it is released while waiting so the user can use the session.
#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn resume_turn_after_usage_limit_with_publication(
    agent: Arc<AsyncMutex<Agent>>,
    held: Option<OwnedMutexGuard<Agent>>,
    session_id: &str,
    error: anyhow::Error,
    system_reminder: Option<String>,
    event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm: &LiveTurnSwarmContext,
    on_wait: OnUsageLimitWait<'_>,
    publication: Option<&super::super::swarm::TurnPublication>,
    turn_lease: Option<&crate::agent::TurnLease>,
) -> ResumeOutcome {
    let generation = uuid::Uuid::new_v4().to_string();
    // On the heap: the wait and the retry are too large for a worker's stack.
    let resume = Box::pin(resume_turn_after_usage_limit_inner(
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
    ));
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
pub(in crate::server) async fn restore_turn_after_provider_wait(
    agent: Arc<AsyncMutex<Agent>>,
    held: Option<OwnedMutexGuard<Agent>>,
    state: ResumeState,
    event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm: &LiveTurnSwarmContext,
    on_wait: OnUsageLimitWait<'_>,
    publication: Option<&super::super::swarm::TurnPublication>,
    turn_lease: Option<&crate::agent::TurnLease>,
) -> ResumeOutcome {
    let session_id = state.session_id.clone();
    let generation = state.generation.clone();
    let reminder = state.system_reminder.clone();
    // On the heap: the wait and the retry are too large for a worker's stack.
    let resume = Box::pin(resume_turn_after_usage_limit_inner(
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
    ));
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
