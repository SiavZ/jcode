//! Purpose: Drive ambient polling and expose shared runner lifecycle.
//! Invariants: Direct schedules remain serviceable with ambient disabled.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/ambient/runner.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/runner_cycle.rs
//! ├── crates/jcode-app-core/src/ambient/runner_delivery.rs
//! ├── crates/jcode-app-core/src/ambient/runner_projection.rs
//! ├── crates/jcode-app-core/src/ambient/runner_tests.rs
//! ├── crates/jcode-app-core/src/ambient/workflow_mirror.rs
//! ├── crates/jcode-app-core/src/ambient_scheduler.rs
//! ├── crates/jcode-app-core/src/channel.rs
//! ├── crates/jcode-app-core/src/notifications.rs
//! ├── crates/jcode-app-core/src/tool/ambient.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/safety.rs
//! ├── external: chrono [runtime]
//! ├── external: jcode-agent-runtime [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/ambient/runner.rs
//! ├── crates/jcode-app-core/src/ambient.rs
//! ├── crates/jcode-app-core/src/ambient/runner_cycle.rs
//! ├── crates/jcode-app-core/src/ambient/runner_delivery.rs
//! ├── crates/jcode-app-core/src/ambient/runner_durable_tests.rs
//! ├── crates/jcode-app-core/src/ambient/runner_live_delivery_tests.rs
//! ├── crates/jcode-app-core/src/ambient/runner_projection.rs
//! ├── crates/jcode-app-core/src/ambient/runner_tests.rs
//! └── crates/jcode-app-core/src/ambient_runner.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

//! Background ambient mode runner.
//!
//! Spawned by the server for direct delivery. Manages the lifecycle of
//! ambient cycles: scheduling, spawning agent sessions, handling results, and
//! providing status for the TUI widget and debug socket.

use crate::agent::Agent;
use crate::ambient::{
    self, AmbientCycleResult, AmbientLock, AmbientManager, AmbientState, AmbientStatus,
    CycleStatus, ScheduleTarget, ScheduledItem,
};
use crate::ambient_scheduler::{AdaptiveScheduler, AmbientSchedulerConfig};
use crate::config::config;
use crate::logging;
use crate::memory::MemoryManager;
use crate::notifications::NotificationDispatcher;
use crate::provider::Provider;
use crate::safety::SafetySystem;
use crate::session::Session;
use crate::tool;
use crate::tool::ambient as ambient_tools;
use chrono::Utc;
use jcode_agent_runtime::{
    InterruptSignal, SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, RwLock};

#[path = "runner_cycle.rs"]
mod cycle;
#[path = "runner_delivery.rs"]
mod delivery;
#[path = "runner_projection.rs"]
mod projection;

const MAX_IDLE_POLL: Duration = Duration::from_secs(30);

fn next_poll(mgr: &AmbientManager, now: chrono::DateTime<Utc>, paused: bool) -> (bool, Duration) {
    let next = if !paused && ambient_allowed(&mgr.state().status) {
        // A running marker is authoritative only while the file lock is held.
        match mgr.state().status {
            AmbientStatus::Running { .. } => Some(now),
            _ => mgr.next_cycle(now),
        }
    } else {
        None
    };
    let sleep = next
        .into_iter()
        .chain(mgr.queue().next_direct)
        .map(|at| (at - now).to_std().unwrap_or_default())
        .min()
        .unwrap_or(MAX_IDLE_POLL)
        .clamp(Duration::from_millis(100), MAX_IDLE_POLL);
    (next.is_some_and(|at| at <= now), sleep)
}

/// Re-read enabled on each loop iteration, without overriding an explicit stop.
/// Config edits take effect on the next wake, not on the config cache's cadence.
fn ambient_allowed(status: &AmbientStatus) -> bool {
    config().ambient.enabled && !matches!(status, AmbientStatus::Disabled)
}

/// Shared ambient runner state, accessible from the server, debug socket, and TUI.
#[derive(Clone)]
pub struct AmbientRunnerHandle {
    inner: Arc<AmbientRunnerInner>,
}

struct AmbientRunnerInner {
    /// Wake notify (nudge the loop to re-check sooner)
    wake_notify: Notify,
    /// Held for the loop lifetime, including while ambient cycles are disabled.
    running: tokio::sync::Semaphore,
    /// Safety system shared with ambient tools
    safety: Arc<SafetySystem>,
    /// Notification dispatcher for push/email/desktop alerts
    notifier: NotificationDispatcher,
    /// Number of active user sessions (for pause logic)
    active_user_sessions: Arc<RwLock<usize>>,
    /// Daemon-owned workflow store, opened lazily beside the scheduled queue.
    workflows: std::sync::Mutex<Option<ambient::workflow_mirror::WorkflowMirror>>,
    /// Session id, reply queue and stop signal for the current headless ambient agent only.
    active_cycle: RwLock<Option<(String, SoftInterruptQueue, InterruptSignal)>>,
}

impl AmbientRunnerHandle {
    pub fn new(safety: Arc<SafetySystem>) -> Self {
        Self::with_client_count(safety, Arc::default())
    }

    pub(crate) fn with_client_count(
        safety: Arc<SafetySystem>,
        active_user_sessions: Arc<RwLock<usize>>,
    ) -> Self {
        Self {
            inner: Arc::new(AmbientRunnerInner {
                wake_notify: Notify::new(),
                running: tokio::sync::Semaphore::new(1),
                safety,
                notifier: NotificationDispatcher::new(),
                active_user_sessions,
                workflows: std::sync::Mutex::new(None),
                active_cycle: RwLock::new(None),
            }),
        }
    }

    /// Nudge the ambient loop to check sooner (e.g., after session close/crash).
    pub fn nudge(&self) {
        self.inner.wake_notify.notify_one();
    }

    /// Check if the runner loop is active.
    pub async fn is_running(&self) -> bool {
        self.inner.running.available_permits() == 0
    }

    /// Get current ambient state snapshot.
    pub async fn state(&self) -> AmbientState {
        let mut state = AmbientState::load().unwrap_or_default();
        // A live pause is a projection. Keep the durable deadline intact for resume.
        if ambient_allowed(&state.status)
            && config().ambient.pause_on_active_session
            && *self.inner.active_user_sessions.read().await > 0
            && !matches!(state.status, AmbientStatus::Running { .. })
        {
            state.status = AmbientStatus::Paused {
                reason: "user session active".into(),
            };
        }
        state
    }

    /// Get a reference to the safety system (for debug socket permission commands).
    pub fn safety(&self) -> &Arc<SafetySystem> {
        &self.inner.safety
    }

    /// Inject a message from an external channel (Telegram, Discord, etc.)
    /// into the active ambient cycle as a user message.
    /// If a cycle is running, the message goes in via soft interrupt (immediate).
    /// If no cycle is running, the message is saved as a directive and a cycle is triggered.
    /// Returns true if injected into active cycle, false if queued as directive.
    pub async fn inject_message(&self, text: &str, source: &str) -> bool {
        let queue = self.inner.active_cycle.read().await;
        if let Some((session_id, q, stop)) = queue.as_ref()
            && !stop.is_set()
        {
            let content = format!("[{} message from user]\n{}", source, text);
            // On disk until the cycle's transcript holds it: a killed daemon or
            // a cycle that ends first leaves it to the next cycle.
            if let Err(error) = crate::util::run_blocking_io(|| {
                ambient::add_directive(content.clone(), session_id.clone())
            }) {
                logging::error(&format!("Failed to save {source} message: {error:#}"));
            }
            let mut q = q.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            q.push(SoftInterruptMessage {
                content,
                images: Vec::new(),
                urgent: false,
                source: SoftInterruptSource::User,
                client_id: None,
            });
            drop(q);
            crate::wait_registry::notify_user_input(session_id);
            logging::info(&format!(
                "{} message injected into active ambient cycle: {}",
                source,
                crate::util::truncate_str(text, 60)
            ));
            return true;
        }
        drop(queue);

        // No active cycle — save as directive and trigger a wake
        let source_id = format!("{}_{}", source, chrono::Utc::now().timestamp());
        if let Err(e) = ambient::add_directive(text.to_string(), source_id) {
            logging::error(&format!("Failed to save {} directive: {}", source, e));
        }
        self.nudge();
        false
    }

    /// A message that arrived after the cycle's last read is still a directive.
    /// Take it off the queue, so the closing session does not keep it as well.
    fn leave_unread_messages(&self, agent: &crate::agent::Agent) {
        let queue = agent.soft_interrupt_queue();
        let unread = std::mem::take(
            &mut *queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if unread
            .iter()
            .any(|message| message.source == SoftInterruptSource::User)
        {
            self.nudge();
        }
        let ids = unread.into_iter().filter_map(|message| message.client_id);
        agent.forget_soft_interrupts(ids.collect());
    }

    pub async fn trigger(&self) -> anyhow::Result<()> {
        AmbientState::update(|state| {
            anyhow::ensure!(ambient_allowed(&state.status), "Ambient mode is disabled");
            state.status = AmbientStatus::Idle;
            Ok(())
        })?;
        self.nudge();
        Ok(())
    }

    pub async fn stop(&self) -> anyhow::Result<()> {
        let active = self.inner.active_cycle.read().await;
        AmbientState::update(|state| {
            state.status = AmbientStatus::Disabled;
            Ok(())
        })?;
        // A quick restart can clear Disabled before the next journal poll.
        if let Some((_, _, signal)) = active.as_ref() {
            signal.fire();
        }
        self.nudge();
        Ok(())
    }

    pub async fn start(&self, provider: Arc<dyn Provider>) -> anyhow::Result<bool> {
        anyhow::ensure!(
            config().ambient.enabled,
            "Ambient mode is not enabled in config"
        );
        let resumed = AmbientState::update(|state| {
            if matches!(state.status, AmbientStatus::Disabled) {
                state.status = AmbientStatus::Idle;
                return Ok(true);
            }
            Ok(false)
        })?;
        if self.is_running().await {
            self.nudge();
            return Ok(resumed);
        }
        tokio::spawn(self.clone().run_loop(provider));
        Ok(true)
    }

    /// The delivery loop outlives ambient stop/start transitions.
    pub async fn run_loop(self, provider: Arc<dyn Provider>) {
        let Ok(_running) = self.inner.running.try_acquire() else {
            return;
        };
        logging::info("Ambient runner: starting background loop");

        // Spawn reply pollers only when ambient mode is enabled at startup; scheduled
        // session-targeted scheduled tasks should still work without the ambient-only reply
        // infrastructure.
        if config().ambient.enabled {
            let safety_config = config().safety.clone();
            if safety_config.email_reply_enabled
                && safety_config.email_imap_host.is_some()
                && safety_config.email_enabled
            {
                let imap_config = safety_config.clone();
                tokio::spawn(async move {
                    crate::notifications::imap_reply_loop(imap_config).await;
                });
                logging::info("Ambient runner: IMAP reply poller spawned");
            }

            // Spawn reply pollers for all configured message channels
            // (Telegram, Discord, etc.)
            let channel_registry = crate::channel::ChannelRegistry::from_config(&safety_config);
            channel_registry.spawn_reply_loops(&self);
        }

        let amb_config = &config().ambient;
        let scheduler_config = AmbientSchedulerConfig {
            min_interval_minutes: amb_config.min_interval_minutes,
            max_interval_minutes: amb_config.max_interval_minutes,
            pause_on_active_session: amb_config.pause_on_active_session,
            ..Default::default()
        };
        let mut scheduler = AdaptiveScheduler::new(scheduler_config);

        // Initialize safety system for ambient tools
        ambient_tools::init_safety_system(Arc::clone(&self.inner.safety));

        loop {
            // Claiming removes items from disk before delivery starts. A
            // private daemon must not retire between these two operations.
            let delivery =
                crate::server::reserve_per_run_delivery(crate::runtime_activity::global()).await;
            if let Err(error) = self.deliver_ready_direct_items(&provider).await {
                logging::error(&format!("Scheduled delivery failed: {error:#}"));
            }
            drop(delivery);

            scheduler.set_user_active(*self.inner.active_user_sessions.read().await > 0);
            scheduler.config.pause_on_active_session = config().ambient.pause_on_active_session;
            let mut sleep = MAX_IDLE_POLL;
            let cycle = (|| -> anyhow::Result<_> {
                let mgr = AmbientManager::new()?;
                let (due, delay) = next_poll(&mgr, Utc::now(), scheduler.should_pause());
                if !due {
                    sleep = delay;
                    return Ok(None);
                }
                let Some(lock) = AmbientLock::try_acquire()? else {
                    sleep = Duration::from_secs(1);
                    return Ok(None);
                };
                // Another daemon may have completed the due work since our snapshot.
                let mut mgr = AmbientManager::new()?;
                Ok(mgr.begin_cycle()?.then_some((lock, mgr)))
            })();
            let (_lock, mut mgr) = match cycle {
                Ok(Some(cycle)) => cycle,
                other => {
                    if let Err(error) = other {
                        logging::error(&format!("Ambient runner: {error:#}"));
                    }
                    tokio::select! {
                        _ = self.inner.wake_notify.notified() => {},
                        _ = tokio::time::sleep(sleep) => {},
                    }
                    continue;
                }
            };
            // Drop stale permission requests whose originating session is no longer active.
            match self
                .inner
                .safety
                .expire_dead_session_requests("ambient_runner_gc")
            {
                Ok(expired) if !expired.is_empty() => {
                    logging::info(&format!(
                        "Ambient runner: expired {} stale permission request(s)",
                        expired.len()
                    ));
                }
                Ok(_) => {}
                Err(e) => {
                    logging::warn(&format!(
                        "Ambient runner: failed to expire stale permission requests: {}",
                        e
                    ));
                }
            }

            logging::info("Ambient runner: starting ambient cycle");
            let cycle_provider = provider.fork();
            let cycle_result = self.run_cycle(&cycle_provider).await;

            match &cycle_result {
                Ok(result) if matches!(result.status, CycleStatus::Complete) => {
                    scheduler.on_successful_cycle()
                }
                _ => scheduler.on_rate_limit_hit(),
            }
            let interval = scheduler.provider_interval(cycle_provider.as_ref());
            let adaptive_wake =
                Utc::now() + chrono::Duration::seconds(interval.as_secs().max(1) as i64);
            if let Err(error) = mgr.finish_cycle(cycle_result.as_ref().ok(), Some(adaptive_wake)) {
                logging::error(&format!("Cannot record ambient cycle: {error:#}"));
                // Avoid a tight recovery loop if storage remains unavailable.
                tokio::time::sleep(Duration::from_secs(1)).await;
            }

            match cycle_result {
                Ok(result) => {
                    logging::info(&format!(
                        "Ambient cycle complete: {} memories modified, {} compactions",
                        result.memories_modified, result.compactions
                    ));

                    // Save transcript
                    let transcript = crate::safety::AmbientTranscript {
                        session_id: format!("ambient_{}", Utc::now().format("%Y%m%d_%H%M%S")),
                        started_at: result.started_at,
                        ended_at: Some(result.ended_at),
                        status: match result.status {
                            CycleStatus::Complete => crate::safety::TranscriptStatus::Complete,
                            CycleStatus::Interrupted => {
                                crate::safety::TranscriptStatus::Interrupted
                            }
                            CycleStatus::Incomplete => crate::safety::TranscriptStatus::Incomplete,
                        },
                        provider: cycle_provider.name().to_string(),
                        model: cycle_provider.model(),
                        actions: Vec::new(),
                        pending_permissions: self.inner.safety.pending_requests().len(),
                        summary: Some(result.summary.clone()),
                        compactions: result.compactions,
                        memories_modified: result.memories_modified,
                        conversation: result.conversation.clone(),
                    };
                    let _ = self.inner.safety.save_transcript(&transcript);

                    // Send notifications (fire-and-forget)
                    self.inner.notifier.dispatch_cycle_summary(&transcript);

                    // Stored memories are recalled directly by Jev, so ambient
                    // cycles must not initialize or backfill an embedding model.
                }
                Err(e) => {
                    logging::error(&format!("Ambient cycle failed: {}", e));
                }
            }
            // Re-read the queue immediately, including direct tasks added during this cycle.
        }
    }
}

// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "runner_tests.rs"]
mod runner_tests;
