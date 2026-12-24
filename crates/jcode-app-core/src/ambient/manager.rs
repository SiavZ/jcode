//! Purpose: Create schedules and expose ambient state and queue transactions.
//! Invariants: Accepted schedules persist before returning IDs.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/manager.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/paths.rs
//! ├── crates/jcode-app-core/src/ambient/persistence.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── external: anyhow [runtime]
//! ├── external: chrono [runtime]
//! └── external: rand [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/ambient/manager.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-tui/src/tui/app/helpers/widget_tests.rs
//! └── crates/jcode-tui/src/tui/app/helpers_environment.rs
use anyhow::Result;
use chrono::Utc;

use super::paths::{ambient_dir, queue_path, transcripts_dir};
use super::{
    AmbientCycleResult, AmbientState, AmbientStatus, ScheduleRequest, ScheduledItem, ScheduledQueue,
};
use crate::config::config;

// ---------------------------------------------------------------------------
// AmbientManager
// ---------------------------------------------------------------------------

pub struct AmbientManager {
    state: AmbientState,
    queue: ScheduledQueue,
}

impl AmbientManager {
    pub fn queue_mut(&mut self) -> &mut ScheduledQueue {
        &mut self.queue
    }
    /// The runner calls this from a Tokio worker on every poll.
    pub fn new() -> Result<Self> {
        crate::util::run_blocking_io(|| {
            // Ensure storage layout exists
            let _ = ambient_dir()?;
            let _ = transcripts_dir()?;

            let state = AmbientState::load()?;
            let queue = ScheduledQueue::load(queue_path()?);

            Ok(Self { state, queue })
        })
    }

    pub fn is_enabled() -> bool {
        config().ambient.enabled
    }

    pub fn should_run(&self) -> bool {
        let now = Utc::now();
        Self::is_enabled() && self.next_cycle(now).is_some_and(|at| at <= now)
    }

    pub(super) fn next_cycle(&self, now: chrono::DateTime<Utc>) -> Option<chrono::DateTime<Utc>> {
        match self.state.status {
            AmbientStatus::Disabled
            | AmbientStatus::Paused { .. }
            | AmbientStatus::Running { .. } => None,
            AmbientStatus::Idle => Some(now),
            AmbientStatus::Scheduled { next_wake } => {
                if super::has_pending_directives() {
                    return Some(now);
                }
                Some(
                    self.queue
                        .next_ambient
                        .map_or(next_wake, |due| due.min(next_wake)),
                )
            }
        }
    }

    /// The caller holds the cycle lock. A persisted Running marker has no live owner.
    pub(super) fn begin_cycle(&mut self) -> Result<bool> {
        AmbientState::update(|state| {
            self.state = state.clone();
            if matches!(state.status, AmbientStatus::Running { .. }) {
                self.state.status = AmbientStatus::Idle;
            }
            if !self.should_run() {
                return Ok(false);
            }
            state.status = AmbientStatus::Running {
                detail: "starting cycle".into(),
            };
            Ok(true)
        })
    }

    pub fn record_cycle_result(&mut self, result: AmbientCycleResult) -> Result<()> {
        self.finish_cycle(Some(&result), None)
    }

    pub(super) fn finish_cycle(
        &mut self,
        result: Option<&AmbientCycleResult>,
        adaptive_wake: Option<chrono::DateTime<Utc>>,
    ) -> Result<()> {
        // Start from the pre-cycle count: end_ambient_cycle also checkpoints its summary.
        let mut completed = self.state.clone();
        let mut scheduled = Ok(());
        if let Some(result) = result {
            completed.record_cycle(result);
            if let Some(mut req) = result.next_schedule.clone() {
                if let AmbientStatus::Scheduled { next_wake } = completed.status {
                    req.wake_at = Some(next_wake);
                }
                scheduled = self.schedule(req).map(|_| ());
            }
        }
        if let Some(adaptive) = adaptive_wake {
            let next_wake = match completed.status {
                AmbientStatus::Scheduled { next_wake } if result.is_some() => {
                    next_wake.min(adaptive)
                }
                _ => adaptive,
            };
            completed.status = AmbientStatus::Scheduled { next_wake };
        }
        AmbientState::update(|state| {
            // Keep a stop or trigger issued while the agent was running.
            if adaptive_wake.is_some() && !matches!(state.status, AmbientStatus::Running { .. }) {
                completed.status = state.status.clone();
            }
            *state = completed.clone();
            Ok(())
        })?;
        self.state = completed;
        scheduled
    }

    /// Remove and return all ready scheduled items.
    pub fn take_ready_items(&mut self) -> Vec<ScheduledItem> {
        self.queue.pop_ready()
    }

    /// Remove and return only ready items targeted at direct delivery into a
    /// specific resumed or spawned session.
    pub fn take_ready_direct_items(&mut self) -> Vec<ScheduledItem> {
        self.queue.take_ready_direct_items()
    }

    /// Add a schedule request to the queue. Returns the item ID.
    pub fn schedule(&mut self, request: ScheduleRequest) -> Result<String> {
        let item = Self::scheduled_item(request);
        let id = item.id.clone();
        self.queue.try_push(item)?;
        Ok(id)
    }

    pub(super) fn scheduled_item(request: ScheduleRequest) -> ScheduledItem {
        let id = format!("sched_{:032x}", rand::random::<u128>());
        let scheduled_for = request.wake_at.unwrap_or_else(|| {
            Utc::now() + chrono::Duration::minutes(request.wake_in_minutes.unwrap_or(30) as i64)
        });

        ScheduledItem {
            id: id.clone(),
            scheduled_for,
            context: request.context,
            priority: request.priority,
            target: request.target,
            created_by_session: request.created_by_session,
            created_at: Utc::now(),
            working_dir: request.working_dir,
            task_description: request.task_description,
            relevant_files: request.relevant_files,
            git_branch: request.git_branch,
            additional_context: request.additional_context,
        }
    }

    /// Cancel a queued scheduled item by ID.
    pub fn cancel_schedule(&mut self, id: &str) -> Result<Option<ScheduledItem>> {
        self.queue.remove_by_id(id)
    }

    pub fn state(&self) -> &AmbientState {
        &self.state
    }

    pub fn queue(&self) -> &ScheduledQueue {
        &self.queue
    }
}
