// Purpose: Own live task maps, status paths, delivery holds and process-wide task identity.
// Invariants: Publish status through atomic replacement and treat ambiguous or missing owner evidence as inconclusive.
// Outbound module/file tree:
// crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/claim_tests.rs
// ├── crates/jcode-base/src/background/cleanup.rs
// ├── crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background/elapsed_review.rs
// ├── crates/jcode-base/src/background/handoff.rs
// ├── crates/jcode-base/src/background/handoff_exit_tests.rs
// ├── crates/jcode-base/src/background/live_output_tests.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/background/ownership.rs
// ├── crates/jcode-base/src/background/preview.rs
// ├── crates/jcode-base/src/background/preview_tests.rs
// ├── crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background/responsiveness_tests.rs
// ├── crates/jcode-base/src/background/scoped.rs
// ├── crates/jcode-base/src/background/snapshots.rs
// ├── crates/jcode-base/src/background/stall_watchdog.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/background/transaction_tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/platform.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: libc [runtime]
// ├── external: rand [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background.rs
// ├── crates/jcode-app-core/src/agent/handoff_deadline_cleanup_tests.rs
// ├── crates/jcode-app-core/src/agent/handoff_live_output_tests.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff_contract_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/dispatch.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/interruption.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/memory.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/lifecycle/shutdown.rs
// ├── crates/jcode-app-core/src/server/lifecycle/tests.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/tests.rs
// ├── crates/jcode-app-core/src/server/runtime_memory_sampling.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/serverless_runtime/turn_handoff.rs
// ├── crates/jcode-app-core/src/tool/agentgrep.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_helpers_01_tests.rs
// ├── crates/jcode-app-core/src/tool/agentgrep_tests.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/bash/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash/streams.rs
// ├── crates/jcode-app-core/src/tool/bash_promoted_tests.rs
// ├── crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/background_timeouts.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/client_identity.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/handoff.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/progress_reporting.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/session_environment.rs
// ├── crates/jcode-app-core/src/tool/bg.rs
// ├── crates/jcode-app-core/src/tool/bg/actions.rs
// ├── crates/jcode-app-core/src/tool/bg/tests.rs
// ├── crates/jcode-app-core/src/tool/bg/wait.rs
// ├── crates/jcode-app-core/src/tool/bg_delivery.rs
// ├── crates/jcode-app-core/src/tool/bg_delivery_tests.rs
// ├── crates/jcode-app-core/src/tool/bridge_reload.rs
// ├── crates/jcode-app-core/src/tool/codemode.rs
// ├── crates/jcode-app-core/src/tool/codemode_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/sandbox_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/dispatch.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker/local.rs
// ├── crates/jcode-app-core/src/tool/remote_exec_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_execution.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reconcile_bootstrap_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/builds.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/reconciliation.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo_execution_tests.rs
// ├── crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/claim_tests.rs
// ├── crates/jcode-base/src/background/cleanup.rs
// ├── crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background/elapsed_review.rs
// ├── crates/jcode-base/src/background/handoff_exit_tests.rs
// ├── crates/jcode-base/src/background/live_output_tests.rs
// ├── crates/jcode-base/src/background/reconciliation.rs
// ├── crates/jcode-base/src/background/registration.rs
// ├── crates/jcode-base/src/background/reload.rs
// ├── crates/jcode-base/src/background/reload/tests.rs
// ├── crates/jcode-base/src/background/responsiveness_tests.rs
// ├── crates/jcode-base/src/background/snapshots.rs
// ├── crates/jcode-base/src/background/stall_watchdog.rs
// ├── crates/jcode-base/src/background/status.rs
// ├── crates/jcode-base/src/background/tests.rs
// ├── crates/jcode-base/src/background/tests/cancellation.rs
// ├── crates/jcode-base/src/background/tests/progress.rs
// ├── crates/jcode-base/src/background/tests/recovery.rs
// ├── crates/jcode-base/src/background/transaction_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/history.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/tests/background_todo_dependencies.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── src/cli/commands/tests/run_dependencies.rs
// ├── src/cli/commands/todo_followup.rs
// └── src/cli/commands/todo_followup/todo_state.rs
//! Background task execution manager
//!
//! Allows tools to run in the background and notify the agent when complete.
//! Uses file-based storage for crash resilience + event channel for real-time notifications.

use crate::bus::{
    BackgroundTaskCompleted, BackgroundTaskProgress, BackgroundTaskProgressEvent,
    BackgroundTaskStatus, Bus, BusEvent,
};
use anyhow::Result;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::fs;
use tokio::sync::{Mutex, RwLock, watch};
use tokio::task::JoinHandle;
use tokio::time::{Duration, Instant as TokioInstant, MissedTickBehavior};

mod elapsed_review;
mod model;
mod ownership;
mod preview;
#[cfg(test)]
mod preview_tests;
#[path = "background/reconciliation.rs"]
mod reconciliation;
mod scoped;
#[path = "background/stall_watchdog.rs"]
mod stall_watchdog;

pub(crate) use model::process_instance_token;
pub use model::{
    BackgroundCleanupResult, BackgroundTaskEventKind, BackgroundTaskEventRecord,
    BackgroundTaskInfo, BackgroundTaskWaitReason, BackgroundTaskWaitResult,
    RunningBackgroundProgress, TaskResult, TaskStatusFile, format_progress_display,
    format_progress_summary, render_progress_bar,
};
use model::{
    EXIT_MARKER_PREFIX, RunningTask, normalize_delivery, progress_equivalent,
    progress_event_record, progress_wait_reason, push_task_event, task_dir, terminal_event_record,
};

mod adoption;
mod cancellation;
mod delivery;
mod handoff;
mod registration;
mod snapshots;
mod status;
use handoff::lock_ignoring_poison;
pub use handoff::{HandoffHold, HandoffProcess, ToolHandoff};

/// Replace `path` by renaming a fully written temporary file over it, so a
/// concurrent reader never sees it half-written and a hard link to the old
/// file (a shell's live log) keeps its contents.
async fn replace_file(path: &std::path::Path, contents: impl AsRef<[u8]>) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    let replaced = match fs::write(&tmp, contents.as_ref()).await {
        // Commit under the caller's update lock, not in an uncancellable worker
        // that could overwrite a later cancellation. std supports open readers
        // on modern Windows via FileRenameInfoEx.
        Ok(()) => std::fs::rename(&tmp, path),
        Err(error) => Err(error),
    };
    if let Err(error) = replaced {
        // Keep the old file: a stale record beats a task that vanished.
        let _ = fs::remove_file(&tmp).await;
        crate::logging::warn(&format!(
            "Could not replace background task file {}: {error}",
            path.display()
        ));
    }
}

/// Manages background task execution
#[derive(Clone)]
pub struct BackgroundTaskManager {
    tasks: Arc<RwLock<HashMap<String, RunningTask>>>,
    /// Serializes status updates, including completion and delivery flag capture,
    /// so stale Running snapshots cannot replace terminal status.
    progress_updates: Arc<Mutex<()>>,
    /// Live stall watchdogs by task id. Each entry is a spawned monitor that
    /// fires a [`BusEvent::BackgroundTaskStalled`] after its task produces no
    /// output bytes and no progress events for the configured window.
    stall_watchdogs: Arc<RwLock<HashMap<String, JoinHandle<()>>>>,
    /// Status files already seen in a terminal state by [`Self::sweep`]. A
    /// finished task never runs again, so the periodic sweep skips them.
    settled: Arc<Mutex<std::collections::HashSet<PathBuf>>>,
    held_deliveries: HeldDeliveries,
    /// Tasks a reload waits for, unless the record could not take them.
    reload_wakes: Arc<std::sync::Mutex<HashMap<String, reload::ReloadWake>>>,
    /// The startup orphan sweep, run once per process. A session resume waits
    /// for it, so it cannot drain pending completions before the sweep adds
    /// its own.
    startup_sweep: Arc<tokio::sync::OnceCell<usize>>,
    output_dir: PathBuf,
}

/// Tasks whose model delivery a `bg wait` holds, with the terminal snapshot
/// whose wake was suppressed while the foreground waiter owns delivery.
/// Process-local, so a reload or crash drops every hold.
type HeldDeliveries = Arc<std::sync::Mutex<HashMap<String, Option<TaskStatusFile>>>>;

/// The wake a completion publishes with: none while a `bg wait` holds it.
fn held_wake(held: &HeldDeliveries, status: &TaskStatusFile, wake: bool) -> bool {
    let mut held = held
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match held.get_mut(&status.task_id) {
        Some(completion) => {
            if wake {
                *completion = Some(status.clone());
            }
            false
        }
        None => wake,
    }
}

impl BackgroundTaskManager {
    /// Create a manager rooted at a specific output directory.
    ///
    /// Primarily for tests; production code should use [`global`].
    pub fn with_output_dir(output_dir: PathBuf) -> Self {
        if let Err(error) = std::fs::create_dir_all(&output_dir) {
            crate::logging::warn(&format!(
                "Cannot create background task output directory {}: {error}",
                output_dir.display()
            ));
        }
        Self {
            tasks: Arc::new(RwLock::new(HashMap::new())),
            progress_updates: Arc::new(Mutex::new(())),
            stall_watchdogs: Arc::new(RwLock::new(HashMap::new())),
            settled: Arc::new(Mutex::new(std::collections::HashSet::new())),
            held_deliveries: Arc::default(),
            reload_wakes: Arc::default(),
            startup_sweep: Arc::default(),
            output_dir,
        }
    }

    /// Create a new background task manager
    pub fn new() -> Self {
        Self::with_output_dir(task_dir())
    }

    /// Generate a short, unique task ID
    fn generate_task_id() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        const TASK_ID_ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";

        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .to_string();
        let rand_part: String = (0..4)
            .map(|_| {
                let idx = (rand::random::<u8>() as usize) % TASK_ID_ALPHABET.len();
                TASK_ID_ALPHABET[idx] as char
            })
            .collect();
        let suffix = &timestamp[timestamp.len().saturating_sub(6)..];
        format!("{suffix}{rand_part}")
    }

    pub fn output_path_for(&self, task_id: &str) -> PathBuf {
        self.output_dir.join(format!("{task_id}.output"))
    }

    pub fn status_path_for(&self, task_id: &str) -> PathBuf {
        self.output_dir.join(format!("{task_id}.status.json"))
    }

    fn publish_task_started_activity(
        task_id: &str,
        tool_name: &str,
        display_name: Option<&str>,
        session_id: &str,
        _notify: bool,
    ) {
        // Lifecycle visibility is independent of transcript delivery and agent wake.
        let label = crate::message::background_task_display_label(tool_name, display_name);
        let safe_label = label.replace('`', "'");
        Bus::global().publish(BusEvent::UiActivity(crate::bus::UiActivity::background(
            Some(session_id.to_string()),
            format!(
                "**Background task started** `{}` · `{}`\n\nJcode is running this in the background. Progress, checkpoints, and completion will appear here.",
                task_id, safe_label
            ),
            Some(format!("Background task started · {}", label)),
        )));
    }

    fn status_duration_secs(started_at: &str, completed_at: DateTime<Utc>) -> Option<f64> {
        DateTime::parse_from_rfc3339(started_at)
            .ok()
            .and_then(|started| (completed_at - started.with_timezone(&Utc)).to_std().ok())
            .map(|duration| duration.as_secs_f64())
    }

    fn parse_exit_code_from_output(output: &str) -> Option<i32> {
        output.lines().rev().find_map(|line| {
            let trimmed = line.trim();
            let suffix = trimmed.strip_prefix(EXIT_MARKER_PREFIX)?;
            let suffix = suffix.strip_suffix(" ---")?;
            suffix.trim().parse::<i32>().ok()
        })
    }

    async fn read_status_file(&self, path: &std::path::Path) -> Option<TaskStatusFile> {
        let content = fs::read_to_string(path).await.ok()?;
        serde_json::from_str(&content).ok()
    }

    async fn write_status_file(&self, path: &std::path::Path, status: &TaskStatusFile) {
        if let Ok(json) = serde_json::to_string_pretty(status) {
            replace_file(path, json).await;
        }
    }

    /// True when a non-detached `Running` status file provably belongs to a
    /// process image that no longer exists, so no future can ever finalize it.
    ///
    /// Rules, deliberately conservative because the task dir is shared by
    /// every jcode process on the machine:
    /// - Terminal, detached, or pid-bearing files are never orphans here
    ///   (detached reconciliation is `finalize_detached_status_if_needed`).
    /// - Files owned by this exact process image are never orphans: the
    ///   initial status file is written before the task lands in the live
    ///   map, so "Running + not in map + my instance" can simply mean the
    ///   task is still bootstrapping.
    /// - Files owned by this PID but a different instance token are orphans:
    ///   an exec-based reload replaced the process image, so the owning
    ///   future is gone even though the PID matches.
    /// - Files owned by another PID are orphans only once that process is
    ///   dead.
    /// - Files without owner metadata (written by older builds) are left
    ///   alone; only the explicit startup sweep in
    ///   [`Self::reconcile_orphaned_tasks`] handles those.
    fn status_is_reconcilable_orphan(status: &TaskStatusFile) -> bool {
        if status.status != BackgroundTaskStatus::Running || status.detached || status.pid.is_some()
        {
            return false;
        }
        let Some(owner_pid) = status.owner_pid else {
            return false;
        };
        if status.owner_instance.as_deref() == Some(model::process_instance_token()) {
            return false;
        }
        if owner_pid == std::process::id() {
            return true;
        }
        !crate::platform::is_process_running(owner_pid)
    }

    /// Best-effort synchronous check for whether a task is still live in this process.
    pub fn is_live_task(&self, task_id: &str) -> bool {
        let Ok(tasks) = self.tasks.try_read() else {
            return false;
        };
        tasks.contains_key(task_id)
    }

    /// How often a stall watchdog samples output size and progress state.
    const STALL_POLL_INTERVAL: Duration = Duration::from_secs(5);
    /// Minimum accepted stall window, to keep watchdogs from spamming wakes.
    pub const MIN_STALL_WAKE_SECONDS: u64 = 30;

    /// Stop detached process groups: TERM, then KILL after `_grace` on Unix.
    async fn terminate_detached_groups(pids: &[u32], _grace: std::time::Duration) {
        #[cfg(unix)]
        if !pids.is_empty() {
            for &pid in pids {
                let _ = crate::platform::signal_detached_process_group(pid, libc::SIGTERM);
            }
            tokio::time::sleep(_grace).await;
            for &pid in pids {
                // Probe the group, not the leader: an aborted call's leader
                // can already be gone while its children ignore TERM.
                if crate::platform::signal_detached_process_group(pid, 0).is_ok() {
                    let _ = crate::platform::signal_detached_process_group(pid, libc::SIGKILL);
                }
            }
        }
        #[cfg(windows)]
        for &pid in pids {
            let _ = crate::platform::signal_detached_process_group(pid, 0);
        }
    }
}

impl Default for BackgroundTaskManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Global singleton for background task manager
static BACKGROUND_MANAGER: std::sync::OnceLock<BackgroundTaskManager> = std::sync::OnceLock::new();

/// Get the global background task manager
pub fn global() -> &'static BackgroundTaskManager {
    BACKGROUND_MANAGER.get_or_init(BackgroundTaskManager::new)
}

#[cfg(test)]
mod tests;

#[path = "background/cleanup.rs"]
mod cleanup;

#[path = "background/reload.rs"]
mod reload;

#[cfg(test)]
#[path = "background/transaction_tests.rs"]
mod transaction_tests;

#[cfg(test)]
#[path = "background/handoff_exit_tests.rs"]
mod handoff_exit_tests;

#[cfg(test)]
#[path = "background/claim_tests.rs"]
mod claim_tests;

#[cfg(test)]
#[path = "background/live_output_tests.rs"]
mod live_output_tests;

#[cfg(test)]
#[path = "background/responsiveness_tests.rs"]
mod responsiveness_tests;
