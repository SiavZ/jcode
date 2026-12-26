// Purpose: Decide whether jcode run continues for open todos, waits on tasks or stops.
// Invariants: Incomplete todo pokes stop after the shared attempt limit.
// Outbound module/file tree:
// src/cli/commands/todo_followup.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: futures [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── src/cli/commands/todo_followup/gate_review.rs
// └── src/cli/commands/todo_followup/todo_state.rs
//! Headless continuation, dependency waiting, and completion-review policy.
use std::collections::BTreeSet;
use std::path::Path;

mod gate_review;
mod todo_state;

#[cfg(test)]
pub(super) use gate_review::take_run_gate_digest;
pub(super) use gate_review::{
    build_run_auto_poke_follow_up_from_todos, take_run_gate_digest_if_turn_ended,
};
pub(super) use todo_state::{
    run_actionable_poke_message, run_actionable_todos, run_blocked_notice,
};
#[cfg(test)]
pub(super) use todo_state::{run_cannot_complete_notice, run_user_auth_notice};
use todo_state::{run_goals, run_task_is_waitable, run_todos};

pub(super) fn run_command_auto_poke_enabled() -> bool {
    let Ok(value) = jcode_env::var("JCODE_RUN_AUTO_POKE") else {
        return crate::config::config().features.auto_poke;
    };
    let value = value.trim().to_ascii_lowercase();
    !matches!(value.as_str(), "0" | "false" | "off" | "no")
}

pub(super) fn run_command_auto_poke_max_turns() -> Option<usize> {
    let Ok(value) = jcode_env::var("JCODE_RUN_AUTO_POKE_MAX_TURNS") else {
        return None;
    };
    match value.trim().parse::<usize>() {
        Ok(0) => None,
        Ok(limit) => Some(limit),
        Err(error) => {
            crate::logging::warn(&format!(
                "Ignoring invalid JCODE_RUN_AUTO_POKE_MAX_TURNS: {error}"
            ));
            None
        }
    }
}

#[derive(Debug)]
pub(super) enum RunAutoPokeFollowUp {
    DependencyResolved(String),
    GoalDelivery(String),
    Stopped {
        reason: &'static str,
        notice: String,
        details: serde_json::Value,
    },
    Incomplete {
        count: usize,
        message: String,
    },
    ConfidenceSummary {
        total_todos: usize,
        message: String,
        confidence_spike_challenge: bool,
    },
    /// Deferred quality-check reminder for the points this turn flagged and
    /// never resolved. Delivered once, ahead of the confidence summary.
    GateDigest {
        message: String,
    },
}

#[derive(Default)]
pub(super) struct RunFollowUps {
    turns: usize,
    confidence_spike_challenged: bool,
    gate_digest_delivered: bool,
    delivery: RunDeliveryBudget,
    /// Dependencies whose end only this run tells the model, and has not yet.
    owed: BTreeSet<String>,
    pub(super) incomplete: crate::todo::IncompleteTodoBudget,
}

impl RunFollowUps {
    pub(super) async fn after_turn(
        &mut self,
        session_id: &str,
        max_turns: Option<usize>,
    ) -> Option<RunAutoPokeFollowUp> {
        use crate::todo::{INCOMPLETE_TODO_MAX_ATTEMPTS, is_incomplete_todo};
        use RunAutoPokeFollowUp::*;
        use serde_json::json;

        self.turns += 1;
        // The loaders below turn an unreadable file into "no todos", which would end the run as finished.
        if let Err(error) = crate::todo::ensure_readable(session_id) {
            return Some(Stopped {
                reason: "unreadable_todos",
                notice: format!(
                    "Cannot read this run's todos, so unfinished work may remain: {error:#}"
                ),
                details: json!({}),
            });
        }
        let limit = max_turns.filter(|&max| self.turns >= max);
        let todos = run_todos(session_id);
        let unfinished = todos.iter().filter(|todo| is_incomplete_todo(todo)).count();
        if !run_command_auto_poke_enabled() {
            return (unfinished > 0).then(|| Stopped {
                reason: "disabled",
                notice: "Auto-poke skipped: auto-poke is off.".into(),
                details: json!({}),
            });
        }
        let (actionable, dependency) = prepare_run_todo_follow_up(
            crate::background::global(),
            session_id,
            &todos,
            limit.is_none(),
            &mut self.owed,
        )
        .await;
        if let Some(message) = dependency {
            self.incomplete = Default::default();
            self.gate_digest_delivered = false;
            return Some(DependencyResolved(message));
        }
        if unfinished > 0 && !actionable.iter().any(is_incomplete_todo) {
            let requires_user_auth = todos.iter().any(crate::todo::todo_requires_user_auth);
            let notice = run_blocked_notice(&todos, &run_goals(session_id));
            return Some(Stopped {
                reason: if requires_user_auth { "requires_user_auth" } else if notice.is_some() { "cannot_complete" } else { "turn_limit" },
                notice: notice.unwrap_or_else(|| "Stopped at the turn limit with unfinished todos waiting on background dependencies.".into()),
                details: json!({
                    "requires_user_auth": requires_user_auth,
                    "waiting_on_background": todos.iter().any(|todo| !todo.waiting_on.is_empty()),
                    "max_turns": max_turns,
                }),
            });
        }
        if !self.incomplete.allow_follow_up(&actionable) {
            return Some(Stopped {
                reason: "unchanged_todos",
                notice: format!(
                    "We stopped poking after {INCOMPLETE_TODO_MAX_ATTEMPTS} attempts without todo progress; unfinished todos remain."
                ),
                details: json!({"max_attempts": INCOMPLETE_TODO_MAX_ATTEMPTS, "incomplete_todos": unfinished}),
            });
        }
        if let Some(delivery) =
            self.delivery
                .follow_up(&todos, || run_goals(session_id), limit.is_some())
        {
            return Some(match delivery {
                Ok(message) => GoalDelivery(message),
                Err(reason) => Stopped {
                    reason,
                    notice: format!("Stopped with an undelivered goal ({reason})."),
                    details: json!({}),
                },
            });
        }
        let reviews = crate::config::config().features.todo_gate_digest;
        let digest = take_run_gate_digest_if_turn_ended(
            session_id,
            self.gate_digest_delivered,
            &todos,
            reviews,
        );
        let mut follow_up = build_run_auto_poke_follow_up_from_todos(
            reviews,
            &actionable,
            self.confidence_spike_challenged,
            digest,
        )?;
        let limit_stop = |max: usize, why: String, mut details: serde_json::Value| {
            details["max_turns"] = json!(max);
            Some(Stopped {
                reason: "turn_limit",
                notice: format!("We stopped poking after {max} turn(s); {why}"),
                details,
            })
        };
        match &mut follow_up {
            GateDigest { .. } => {
                if let Some(max) = limit {
                    return limit_stop(
                        max,
                        "some quality-review points are still open.".into(),
                        json!({"gate_digest_pending": true}),
                    );
                }
                self.gate_digest_delivered = true;
            }
            ConfidenceSummary {
                confidence_spike_challenge,
                ..
            } => {
                if let Some(max) = limit {
                    return limit_stop(
                        max,
                        "the agent's completion confidence still needs validation.".into(),
                        json!({"completion_confidence_needs_validation": true}),
                    );
                }
                self.confidence_spike_challenged |= *confidence_spike_challenge;
            }
            Incomplete { count, message } => {
                if let Some(max) = limit {
                    return limit_stop(
                        max,
                        format!("{count} todo(s) are still unfinished."),
                        json!({"incomplete_todos": count}),
                    );
                }
                *message =
                    run_actionable_poke_message(std::mem::take(message), &todos, &actionable);
                self.gate_digest_delivered = false;
            }
            _ => {}
        }
        Some(follow_up)
    }
}

pub(super) const MAX_DELIVERY_ATTEMPTS: usize = 10;

/// Keep a run-wide budget even when the agent alternates goal snapshots.
#[derive(Default)]
pub(super) struct RunDeliveryBudget {
    sent: BTreeSet<String>,
}

impl RunDeliveryBudget {
    pub(super) fn follow_up(
        &mut self,
        todos: &[crate::todo::TodoItem],
        goals: impl FnOnce() -> Vec<crate::todo::TodoGoal>,
        turn_limit_reached: bool,
    ) -> Option<Result<String, &'static str>> {
        // Existing incomplete-work and pause handling takes precedence.
        if todos.iter().any(crate::todo::is_incomplete_todo) {
            return None;
        }
        let message = crate::todo::undelivered_goal_message(todos, &goals())?;
        Some(if turn_limit_reached {
            Err("turn_limit")
        } else if self.sent.contains(&message) {
            Err("unchanged_delivery")
        } else if self.sent.len() >= MAX_DELIVERY_ATTEMPTS {
            Err("delivery_attempt_limit")
        } else {
            self.sent.insert(message.clone());
            Ok(message)
        })
    }
}

/// CLI owns continuation while waiting. Unlike a daemon wake, this resumes the
/// same in-memory agent and preserves capture/NDJSON output routing. Waits live
/// outside run_once's runtime activity guard and never spend the todo budget.
///
/// `owed` keeps the dependencies whose wake this run turned off, across turns.
/// Each one that ended is named once, by the next message that resumes the run.
pub(super) async fn prepare_run_todo_follow_up(
    manager: &crate::background::BackgroundTaskManager,
    session_id: &str,
    todos: &[crate::todo::TodoItem],
    may_resume: bool,
    owed: &mut BTreeSet<String>,
) -> (Vec<crate::todo::TodoItem>, Option<String>) {
    use futures::{FutureExt, StreamExt};

    let dependencies: BTreeSet<_> = todos
        .iter()
        .filter(|todo| {
            crate::todo::is_incomplete_todo(todo) && !crate::todo::todo_requires_user_auth(todo)
        })
        .flat_map(|todo| todo.waiting_on.iter().cloned())
        .filter(|id| {
            // Persisted old/hand-edited todos are not necessarily tool-validated.
            // A dependency is an ID, never a path outside the task directory.
            let mut components = Path::new(id).components();
            matches!(components.next(), Some(std::path::Component::Normal(_)))
                && components.next().is_none()
        })
        .collect();
    loop {
        let mut tasks = Vec::new();
        let mut awaits = Vec::new();
        for id in &dependencies {
            if crate::todo::await_dependency::running(
                &crate::storage::runtime_dir(),
                id,
                session_id,
            ) {
                // This CLI owns continuation, just as for process-backed jobs.
                if let Err(error) =
                    crate::server::set_await_dependency_delivery(id, session_id, true, false)
                {
                    crate::logging::warn(&format!(
                        "Cannot transfer await dependency {id} delivery to headless runner: {error}"
                    ));
                }
                owed.insert(id.clone());
                awaits.push(id.clone());
                continue;
            }
            if let Some(task) = manager.status(id).await
                && task.session_id == session_id
                && task.task_id == *id
            {
                tasks.push(task);
            }
        }
        let actionable = run_actionable_todos(todos, &tasks, session_id);
        let waiting: Vec<_> = tasks
            .iter()
            .filter(|task| run_task_is_waitable(task, session_id))
            .collect();
        for task in &waiting {
            // Prevent a second, daemon-owned turn for the same completion. Do this
            // even for mixed work, whose independent todos remain actionable.
            let saved = match task.wake {
                true => {
                    let id = &task.task_id;
                    manager.update_delivery(id, task.notify, false).await
                }
                false => Ok(Some((*task).clone())),
            };
            match saved {
                // One that ended first is on its way to the model with its wake.
                Ok(saved) => {
                    if saved.is_some_and(|task| run_task_is_waitable(&task, session_id)) {
                        owed.insert(task.task_id.clone());
                    }
                }
                Err(error) => crate::logging::warn(&format!(
                    "Cannot disable daemon wake for dependency {}: {error}",
                    task.task_id
                )),
            }
            if task.stall_wake_seconds.is_some() {
                manager.disarm_stall_watchdog(&task.task_id).await;
            }
        }
        let all_waiting = (!waiting.is_empty() || !awaits.is_empty())
            && !actionable.iter().any(crate::todo::is_incomplete_todo);
        if !all_waiting || !may_resume {
            let running =
                |id: &String| awaits.contains(id) || waiting.iter().any(|task| task.task_id == *id);
            let mut messages = Vec::new();
            if may_resume {
                for id in owed.extract_if(.., |id| dependencies.contains(id) && !running(id)) {
                    messages.push(ended_dependency_message(manager, session_id, &id).await);
                }
            }
            return (
                actionable,
                (!messages.is_empty()).then(|| messages.join("\n\n")),
            );
        }

        let mut waits = futures::stream::FuturesUnordered::new();
        for task in waiting {
            let id = task.task_id.clone();
            waits.push(
                async move {
                    loop {
                        let result = manager
                            .wait(&id, std::time::Duration::from_secs(3600), false)
                            .await;
                        match result {
                            Some(result) if run_task_is_waitable(&result.task, session_id) => {}
                            _ => return id,
                        }
                    }
                }
                .boxed(),
            );
        }
        for id in awaits {
            waits.push(
                async move {
                    while crate::todo::await_dependency::running(
                        &crate::storage::runtime_dir(),
                        &id,
                        session_id,
                    ) {
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                    id
                }
                .boxed(),
            );
        }
        // Look again when any dependency resolves, not only the first task in the
        // todo list: others may have ended too, or stay in flight while newly
        // unblocked work runs.
        if waits.next().await.is_none() {
            crate::logging::warn("Headless dependency wait set unexpectedly empty");
            return (actionable, None);
        }
    }
}

async fn ended_dependency_message(
    manager: &crate::background::BackgroundTaskManager,
    session_id: &str,
    id: &str,
) -> String {
    let mut message = format!(
        "[auto] Background dependency {id} resolved. Reassess the waiting todos and continue newly actionable work. Do not retry failed tasks automatically or work on todos whose other dependencies are still running.\n"
    );
    let status = manager.status(id).await;
    match status.filter(|task| task.session_id == session_id) {
        Some(task) => {
            message.push_str(&format!(
                "Status: {:?}; exit code: {:?}; error: {:?}\n",
                task.status, task.exit_code, task.error
            ));
            if let Some(output) = manager.output(id).await {
                message.push_str("Task output (tail):\n");
                let tail: String = output.chars().rev().take(16_000).collect();
                message.extend(tail.chars().rev());
            }
        }
        None => {
            if let Some(state) =
                crate::todo::await_dependency::load(&crate::storage::runtime_dir(), id)
            {
                message.push_str(&format!("Swarm await result: {:?}", state.final_response));
            } else {
                message.push_str("Task status is unavailable. Inspect or repair the stale dependency instead of waiting for it again.");
            }
        }
    }
    message
}
