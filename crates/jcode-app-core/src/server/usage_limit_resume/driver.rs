// Purpose: Drive a server-initiated turn through usage-limit and overload waits, persisting each wait and resuming until the turn completes or its budget is spent.
// Invariants: A wait is durably recorded before it is announced, a superseded generation stops the loop, and a spent budget clears the wait and fails the turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-core/src/usage_limit_resume.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::super::{turn_failover, update_member_status};
use super::*;
use chrono::{DateTime, Utc};
use futures::FutureExt;
use jcode_provider_core::usage_limit_resume::usage_limit_hint;
use std::{sync::atomic::Ordering, time::Duration};

// ---------------------------------------------------------------------------
// Resume driver shared by every server-initiated turn runner
// ---------------------------------------------------------------------------

/// Called while a turn waits for its reset, e.g. to keep a swarm task's plan
/// progress in step. Receives the plan of the scheduled resume.
pub(in crate::server) type OnUsageLimitWait<'a> =
    &'a (dyn Fn(&UsageLimitResumePlan) -> BoxFuture<'static, ()> + Send + Sync);

/// No-op [`OnUsageLimitWait`].
#[cfg(test)]
pub(in crate::server) fn no_wait_hook(_: &UsageLimitResumePlan) -> BoxFuture<'static, ()> {
    Box::pin(async {})
}

/// How a failed server-initiated turn ended after
/// [`super::resume_turn_after_usage_limit_with_publication`].
pub(in crate::server) enum ResumeOutcome {
    /// The error was not a usage limit. The caller's failure path owns it.
    NotUsageLimit {
        error: anyhow::Error,
        guard: Option<OwnedMutexGuard<Agent>>,
    },
    /// A resume completed the turn. `guard` keeps the agent reserved until
    /// the caller publishes the terminal status.
    Completed {
        guard: OwnedMutexGuard<Agent>,
        completion_report: Option<String>,
    },
    /// The turn failed for good: the resume budget is spent, or a resume hit
    /// another error. `retry_after_secs` is `None` when nothing will retry.
    Failed {
        error: anyhow::Error,
        retry_after_secs: Option<u64>,
        guard: Option<OwnedMutexGuard<Agent>>,
    },
    /// A user message (or another turn) took the session over while the turn
    /// waited. Nothing more to publish for this turn.
    Superseded,
}

pub(super) fn decide_with_budgets(
    error: &anyhow::Error,
    quota: u32,
    overload: u32,
) -> UsageLimitDecision {
    if usage_limit_hint(error).is_some() {
        decide(error, quota)
    } else {
        decide(error, overload)
    }
}

pub(super) fn restored_decision(state: &ResumeState, now: DateTime<Utc>) -> UsageLimitDecision {
    // A retry is charged before its upstream request starts. A crash during
    // that request consumes the attempt, even if it was the final one; replay
    // must not silently grant an unbounded extra attempt on every restart.
    let used = match state.kind {
        ResumeKind::UsageLimit => state.quota_resumes_used,
        ResumeKind::ProviderOverload => state.overload_resumes_used,
    };
    if used >= state.kind.max_resumes() {
        UsageLimitDecision::GiveUp {
            resumes_used: used,
            kind: state.kind,
        }
    } else {
        let delay = (state.resume_at - now).to_std().unwrap_or(Duration::ZERO);
        UsageLimitDecision::Resume(UsageLimitResumePlan {
            delay: delay.max(state.margin),
            attempt: used + 1,
            resume_at: state.resume_at,
            kind: state.kind,
        })
    }
}

pub(super) fn clear_current_wait(session_id: &str, generation: &str) -> anyhow::Result<bool> {
    durable::clear(session_id, Some(generation))
        .map_err(|error| error.context("Could not clear durable provider wait"))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn resume_turn_after_usage_limit_inner(
    agent: Arc<AsyncMutex<Agent>>,
    held: Option<OwnedMutexGuard<Agent>>,
    session_id: &str,
    error: anyhow::Error,
    system_reminder: Option<String>,
    event_tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm: &LiveTurnSwarmContext,
    on_wait: OnUsageLimitWait<'_>,
    publication: Option<&super::super::swarm::TurnPublication>,
    restored: Option<ResumeState>,
    generation: String,
    turn_lease: Option<&crate::agent::TurnLease>,
) -> ResumeOutcome {
    let mut error = error;
    let mut held = held;
    let mut quota_used = restored.as_ref().map_or(0, |s| s.quota_resumes_used);
    let mut overload_used = restored.as_ref().map_or(0, |s| s.overload_resumes_used);
    let mut restored = restored;
    let mut persisted = restored.is_some();
    let mut from_earlier_daemon = persisted;
    let ran = turn_lease.zip(restored.as_ref().map_or(Some(false), |s| s.ran_tools));
    let margin = restored.as_ref().map_or(Duration::ZERO, |s| s.margin);
    let text = "This turn was waiting to retry when Jcode restarted and was not continued. Send a message to continue.";
    let stop = |guard| ResumeOutcome::Failed {
        error: anyhow::anyhow!(text),
        retry_after_secs: None,
        guard,
    };
    if !margin.is_zero() && restored.as_ref().is_some_and(|s| s.in_flight) {
        return stop(held);
    }
    let refused = held
        .as_deref()
        .zip(restored.as_ref())
        .is_some_and(|(agent, state)| parked_after_unsaved_work(agent, state));
    if refused {
        error = anyhow::anyhow!(text);
    }
    loop {
        let wait_started = Utc::now().timestamp_millis();
        // Work the provider reports only with its failure.
        if let Some(lease) = turn_lease
            && jcode_provider_core::recovery::turn_stop(&crate::util::format_error_chain(&error))
                == Some(jcode_provider_core::recovery::TurnStop::CommittedWork)
        {
            lease.ran_tools.store(true, Ordering::Relaxed);
        }
        let unsaved = turn_lease.is_some_and(|l| l.unsaved_work.load(Ordering::Relaxed));
        let decision = if refused || unsaved {
            UsageLimitDecision::NotUsageLimit
        } else if let Some(state) = restored.take() {
            restored_decision(&state, Utc::now())
        } else if held
            .as_deref()
            .is_some_and(|agent| hidden_agent_ran(agent, turn_lease))
        {
            UsageLimitDecision::NotUsageLimit
        } else {
            decide_with_budgets(&error, quota_used, overload_used)
        };
        let plan = match decision {
            UsageLimitDecision::NotUsageLimit if !persisted => {
                return ResumeOutcome::NotUsageLimit { error, guard: held };
            }
            UsageLimitDecision::NotUsageLimit => {
                match clear_current_wait(session_id, &generation) {
                    Ok(true) => {}
                    Ok(false) => return ResumeOutcome::Superseded,
                    Err(storage_error) => {
                        return ResumeOutcome::Failed {
                            error: storage_error,
                            retry_after_secs: None,
                            guard: held,
                        };
                    }
                }
                return ResumeOutcome::Failed {
                    error,
                    retry_after_secs: None,
                    guard: held,
                };
            }
            UsageLimitDecision::GiveUp { resumes_used, kind } => {
                match clear_current_wait(session_id, &generation) {
                    Ok(true) => {}
                    Ok(false) => return ResumeOutcome::Superseded,
                    Err(storage_error) => {
                        return ResumeOutcome::Failed {
                            error: storage_error,
                            retry_after_secs: None,
                            guard: held,
                        };
                    }
                }
                crate::logging::warn(&format!(
                    "{} resume budget spent for {session_id} after {resumes_used} resumes: {error}",
                    kind.label()
                ));
                return ResumeOutcome::Failed {
                    error: anyhow::anyhow!(give_up_message(&error, resumes_used, kind)),
                    retry_after_secs: None,
                    guard: held,
                };
            }
            UsageLimitDecision::Resume(plan) => plan,
        };

        crate::logging::warn(&format!(
            "Server-initiated turn for {session_id} hit a {}; resuming in {}s at {} (attempt {}/{}): {error}",
            plan.kind.label(),
            plan.delay.as_secs(),
            plan.resume_at.format("%H:%M:%S UTC"),
            plan.attempt,
            plan.max_resumes()
        ));
        let mut state = ResumeState {
            session_id: session_id.to_string(),
            generation: generation.clone(),
            resume_at: plan.resume_at,
            quota_resumes_used: quota_used,
            overload_resumes_used: overload_used,
            kind: plan.kind,
            system_reminder: system_reminder.clone(),
            in_flight: false,
            transcript: held.as_deref().and_then(transcript_mark),
            ran_tools: ran.map(|(lease, ran)| ran || lease.ran_tools.load(Ordering::Relaxed)),
            margin,
            terminal: false,
        };
        let ticket = match register_owned_durable_resume(
            &state,
            persisted.then_some(generation.as_str()),
            publication,
        )
        .await
        {
            Ok(Some(ticket)) => {
                persisted = true;
                ticket
            }
            Ok(None) => return ResumeOutcome::Superseded,
            Err(storage_error) => {
                return ResumeOutcome::Failed {
                    error: storage_error
                        .context("Could not persist provider wait; automatic resume not scheduled"),
                    retry_after_secs: None,
                    guard: held,
                };
            }
        };
        let announce_wait = async {
            update_member_status(
                session_id,
                "rate_limited",
                Some(plan.status_detail()),
                &swarm.members,
                &swarm.swarms_by_id,
                Some(&swarm.event_history),
                Some(&swarm.event_counter),
                Some(&swarm.event_tx),
            )
            .await;
            on_wait(&plan).await;
            // `server_resumes` tells attached clients the server owns the
            // resume, so they show when it resumes instead of an error and do
            // not schedule a resend of their own. Terminal errors never set it.
            let _ = event_tx.send(ServerEvent::Error {
                id: 0,
                message: crate::util::format_error_chain(&error),
                retry_after_secs: Some(plan.delay_secs()),
                server_resumes: true,
            });
        };
        if let Some(publication) = publication {
            if !publication.publish_start(announce_wait).await {
                return ResumeOutcome::Superseded;
            }
        } else {
            announce_wait.await;
        }
        let account = if plan.kind == ResumeKind::UsageLimit {
            match held.as_deref() {
                Some(agent) => recovery_account(agent),
                None => recovery_account(&*agent.lock().await),
            }
        } else {
            None
        };
        // Let the user use the session while this turn waits.
        drop(held.take());

        let ran_tools =
            ran.is_none_or(|(lease, ran)| ran || lease.ran_tools.load(Ordering::Relaxed));
        let wait = async {
            tokio::select! {
                ready = ticket.wait_with_usage_checks(plan.delay, account, wait_started, margin) => ready,
                _ = turn_failover::wait_until_follow_up_can_move(&agent, &error), if !ran_tools => true,
            }
        };
        if ticket
            .run_if_current(crate::runtime_activity::wait_without_activity(wait))
            .await
            != Some(true)
        {
            crate::logging::info(&format!(
                "Usage-limit resume for {session_id} was cancelled or replaced"
            ));
            return ResumeOutcome::Superseded;
        }
        #[cfg(test)]
        pause_after_resume_wait_for_test(session_id).await;
        // A status inspection can briefly hold this mutex at the deadline;
        // contention alone does not prove that a new turn superseded us.
        // Real supersession cancels the ticket/publication instead.
        let mut guard = tokio::select! {
            biased;
            _ = ticket.token.cancelled() => return ResumeOutcome::Superseded,
            guard = Arc::clone(&agent).lock_owned() => guard,
        };
        // A wake turn adopts output only Claude Code holds. After a provider
        // switch during the wait, resuming would send the wake to the new
        // model as a prompt, so the turn ends having done nothing.
        if guard.pending_input_has_wake() && !super::super::background_tasks::on_claude_code(&guard)
        {
            if !margin.is_zero() {
                return stop(Some(guard));
            }
            if let Err(error) = clear_current_wait(session_id, &generation) {
                crate::logging::warn(&format!("Could not clear a dropped wake's wait: {error:#}"));
            }
            guard.end_turn_without_reply();
            return ResumeOutcome::Completed {
                guard,
                completion_report: None,
            };
        }
        // The process that held the wake's follow-up is gone, and the follow-up
        // did nothing before the limit: have its session go on with it.
        if std::mem::take(&mut from_earlier_daemon) {
            for wake in guard.pending_wakes() {
                guard.provider_handle().take_back_wake(wake);
            }
        }
        match plan.kind {
            ResumeKind::UsageLimit => quota_used += 1,
            ResumeKind::ProviderOverload => overload_used += 1,
        }
        state.quota_resumes_used = quota_used;
        state.overload_resumes_used = overload_used;
        state.in_flight = true;
        // Charge the retry durably before opening a provider request. A
        // restart during that request must not refill its budget.
        match durable::save(&state, Some(&generation)) {
            Ok(true) => {}
            Ok(false) => return ResumeOutcome::Superseded,
            Err(storage_error) => {
                return ResumeOutcome::Failed {
                    error: storage_error.context("Could not persist provider resume attempt"),
                    retry_after_secs: None,
                    guard: Some(guard),
                };
            }
        }

        let status = update_member_status(
            session_id,
            "running",
            Some(format!(
                "resuming after {} ({}/{})",
                plan.kind.label(),
                plan.attempt,
                plan.max_resumes()
            )),
            &swarm.members,
            &swarm.swarms_by_id,
            Some(&swarm.event_history),
            Some(&swarm.event_counter),
            Some(&swarm.event_tx),
        );
        if ticket
            .run_if_current(async {
                if let Some(publication) = publication {
                    publication.publish_start(status).await
                } else {
                    status.await;
                    true
                }
            })
            .await
            != Some(true)
        {
            return ResumeOutcome::Superseded;
        }
        // The parked error ended this turn for attached clients, and one that
        // attached since never saw it start. Announce the retry under the same
        // identity so they show its output.
        if let Some(lease) = turn_lease
            && event_tx
                .send(ServerEvent::TurnStarted {
                    identity: lease.identity().clone(),
                })
                .is_err()
        {
            crate::logging::debug("Turn events closed before the resumed turn was announced");
        }
        let start_message_index = guard.message_count();
        let signal = guard.graceful_shutdown_signal();
        let turn = async {
            match turn_lease {
                Some(lease) => {
                    let result = guard
                        .resume_reserved_turn_streaming_mpsc(
                            lease,
                            system_reminder.clone(),
                            event_tx.clone(),
                        )
                        .await;
                    // The spent account is asked once more, so nothing its
                    // process began since is cut off; only a second refusal
                    // moves the follow-up.
                    if ran_tools
                        || lease.ran_tools.load(Ordering::Relaxed)
                        || !guard.pending_input_has_wake()
                    {
                        return result;
                    }
                    Box::pin(turn_failover::retry_turn_with_server_failover(
                        &mut guard,
                        lease,
                        result,
                        system_reminder.clone(),
                        event_tx.clone(),
                    ))
                    .await
                }
                None => {
                    guard
                        .resume_turn_streaming_mpsc(system_reminder.clone(), event_tx.clone())
                        .await
                }
            }
        };
        let result = ticket
            .run_if_current(
                std::panic::AssertUnwindSafe(async {
                    match publication {
                        Some(publication) => publication.run(signal, turn).await,
                        None => Some(turn.await),
                    }
                })
                .catch_unwind(),
            )
            .await
            .and_then(|result| {
                result.unwrap_or_else(|_| {
                    Some(Err(anyhow::anyhow!(
                        "Processing task panicked while resuming"
                    )))
                })
            });
        let Some(result) = result else {
            return ResumeOutcome::Superseded;
        };
        match result {
            Ok(()) if !margin.is_zero() && guard.last_turn_no_reply() => {
                return stop(Some(guard));
            }
            Ok(()) => {
                match clear_current_wait(session_id, &generation) {
                    Ok(true) => {}
                    Ok(false) => return ResumeOutcome::Superseded,
                    Err(storage_error) => {
                        return ResumeOutcome::Failed {
                            error: storage_error,
                            retry_after_secs: None,
                            guard: Some(guard),
                        };
                    }
                }
                let completion_report = guard.latest_assistant_text_after(start_message_index);
                return ResumeOutcome::Completed {
                    guard,
                    completion_report,
                };
            }
            Err(next) => {
                error = next;
                held = Some(guard);
            }
        }
    }
}
