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
#[path = "background/reconciliation.rs"]
mod reconciliation;
#[path = "background/stall_watchdog.rs"]
mod stall_watchdog;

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

/// Shared by a tool runner and the call it may later move into a background
/// task (Alt+B or the foreground budget). The handoff happens after the call
/// started, so the call reads it through a task-local set by [`Self::scope`].
#[derive(Default)]
pub struct ToolHandoff {
    requested: std::sync::OnceLock<jcode_agent_runtime::InterruptSignal>,
    handed_off: std::sync::atomic::AtomicBool,
    /// Process groups the call runs (a batch runs several shells).
    pids: std::sync::Mutex<std::collections::HashSet<u32>>,
    /// Files the call's shells write as they run, and the adopting task's
    /// output once adopted. One lock orders adoption against a shell that
    /// starts at the same moment.
    output: std::sync::Mutex<HandoffOutput>,
}

#[derive(Default)]
struct HandoffOutput {
    /// Each shell reads its own file to build its result, so cleanup keeps
    /// every one while the task runs. The first is the one shown live.
    sources: Vec<PathBuf>,
    adopted: Option<PathBuf>,
}

/// Point `target` at `source`'s contents without exposing a missing target.
fn link_live_output(source: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    let mut tmp = target.as_os_str().to_owned();
    tmp.push(format!(".{}.link.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    std::fs::hard_link(source, &tmp)?;
    std::fs::rename(&tmp, target).inspect_err(|_| {
        if let Err(error) = std::fs::remove_file(&tmp) {
            crate::logging::debug(&format!("Cannot remove live output link: {error}"));
        }
    })
}

/// Keeps a process group on its call's [`ToolHandoff`] until dropped.
pub struct HandoffProcess(Option<(Arc<ToolHandoff>, u32)>);

impl Drop for HandoffProcess {
    fn drop(&mut self) {
        if let Some((handoff, pid)) = self.0.take() {
            lock_ignoring_poison(&handoff.pids).remove(&pid);
        }
    }
}

fn lock_ignoring_poison<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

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
        Ok(()) => fs::rename(&tmp, path).await,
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

tokio::task_local! {
    static TOOL_HANDOFF: Arc<ToolHandoff>;
}

impl ToolHandoff {
    /// Run a tool call so it can see a later handoff.
    pub fn scope<F: std::future::Future>(
        self: &Arc<Self>,
        call: F,
    ) -> impl std::future::Future<Output = F::Output> + use<F> {
        TOOL_HANDOFF.scope(Arc::clone(self), call)
    }

    pub fn current_owner() -> Option<Arc<Self>> {
        TOOL_HANDOFF.try_with(Arc::clone).ok()
    }

    pub fn request_signal(&self) -> jcode_agent_runtime::InterruptSignal {
        self.requested
            .get_or_init(jcode_agent_runtime::InterruptSignal::new)
            .clone()
    }

    pub fn requested_handoff_available(&self) -> bool {
        self.requested.get().is_some()
    }

    pub fn request_handoff() -> bool {
        let Some(owner) = Self::current_owner() else {
            return false;
        };
        let Some(signal) = owner.requested.get() else {
            return false;
        };
        if !owner.handed_off.load(std::sync::atomic::Ordering::SeqCst) && !signal.is_set() {
            signal.fire();
        }
        true
    }

    /// True when the running call already belongs to a background task,
    /// which reports its completion.
    pub fn current_handed_off() -> bool {
        TOOL_HANDOFF
            .try_with(|handoff| handoff.handed_off.load(std::sync::atomic::Ordering::SeqCst))
            .unwrap_or(false)
    }

    /// Record a process group the running call owns until the returned guard
    /// drops, so cancelling the task that adopted the call stops it too.
    pub fn track_current_process(pid: u32) -> HandoffProcess {
        TOOL_HANDOFF
            .try_with(|handoff| handoff.track_process(pid))
            .unwrap_or(HandoffProcess(None))
    }

    /// Record a process group on this handoff until the returned guard drops.
    pub fn track_process(self: &Arc<Self>, pid: u32) -> HandoffProcess {
        lock_ignoring_poison(&self.pids).insert(pid);
        HandoffProcess(Some((Arc::clone(self), pid)))
    }

    /// Record a file the running call's shell writes as it runs, so the task
    /// that adopts the call shows that output live, even when the shell
    /// starts after adoption (a later batch subcall, a slow start).
    pub fn set_current_output_file(path: &std::path::Path) {
        let _ = TOOL_HANDOFF.try_with(|handoff| handoff.add_output_source(path));
    }

    fn add_output_source(&self, path: &std::path::Path) {
        let mut output = lock_ignoring_poison(&self.output);
        if output.sources.iter().any(|source| source == path) {
            return;
        }
        if output.sources.is_empty()
            && let Some(target) = &output.adopted
            && let Err(error) = link_live_output(path, target)
        {
            crate::logging::debug(&format!("Cannot show live shell output: {error}"));
        }
        output.sources.push(path.to_path_buf());
    }

    fn output_sources(&self) -> Vec<PathBuf> {
        lock_ignoring_poison(&self.output).sources.clone()
    }

    fn pids(&self) -> Vec<u32> {
        lock_ignoring_poison(&self.pids).iter().copied().collect()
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

    async fn finalize_detached_status_if_needed(
        &self,
        status: TaskStatusFile,
        status_path: &std::path::Path,
    ) -> TaskStatusFile {
        if status.status != BackgroundTaskStatus::Running
            || !status.detached
            || status.pid.is_none()
        {
            return status;
        }
        let owner = self.clone();
        let path = status_path.to_path_buf();
        let fallback = status.clone();
        match tokio::spawn(async move {
            owner
                .finalize_detached_status_if_needed_owned(status, &path)
                .await
        })
        .await
        {
            Ok(status) => status,
            Err(error) => {
                crate::logging::warn(&format!("Background reconciliation failed: {error}"));
                fallback
            }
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

    /// Finalize an orphaned non-detached `Running` status file as `Failed`.
    ///
    /// The owning process's task future died with the process (crash or
    /// exec-based server reload), so without this the file reads `Running`
    /// forever: `bg list`/`bg status` show a phantom task and `bg wait`
    /// blocks until its timeout.
    async fn finalize_orphaned_status_if_needed(
        &self,
        status: TaskStatusFile,
        status_path: &std::path::Path,
    ) -> TaskStatusFile {
        if !Self::status_is_reconcilable_orphan(&status) {
            return status;
        }
        let owner = self.clone();
        let path = status_path.to_path_buf();
        let fallback = status.clone();
        match tokio::spawn(async move {
            owner
                .finalize_orphaned_status_if_needed_owned(status, &path)
                .await
        })
        .await
        {
            Ok(status) => status,
            Err(error) => {
                crate::logging::warn(&format!("Background reconciliation failed: {error}"));
                fallback
            }
        }
    }

    /// [`Self::reconcile_orphaned_tasks`], run at most once in this process.
    pub async fn reconcile_orphaned_tasks_once(&self) -> usize {
        *self
            .startup_sweep
            .get_or_init(|| self.reconcile_orphaned_tasks())
            .await
    }

    /// Startup/reload sweep: mark orphaned non-detached `Running` status
    /// files as `Failed` with a "server reloaded" note.
    ///
    /// Only owner-tagged files are considered, using the liveness rules of
    /// [`Self::status_is_reconcilable_orphan`]. Files without owner metadata
    /// (written by older builds, or by processes that legitimately still run
    /// them) are left untouched: the task dir is shared machine-wide, so
    /// without owner metadata there is no safe way to distinguish a phantom
    /// from another live process's task. Returns how many files were
    /// reconciled.
    pub async fn reconcile_orphaned_tasks(&self) -> usize {
        let mut reconciled = 0;
        let Ok(mut entries) = fs::read_dir(&self.output_dir).await else {
            return reconciled;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(status) = self.read_status_file(&path).await else {
                continue;
            };
            if !Self::status_is_reconcilable_orphan(&status) {
                continue;
            }
            if self.tasks.read().await.contains_key(&status.task_id) {
                continue;
            }
            self.finalize_orphaned_status_if_needed(status, &path).await;
            reconciled += 1;
        }
        reconciled
    }

    pub fn reserve_task_info(&self) -> BackgroundTaskInfo {
        let task_id = Self::generate_task_id();
        let output_file = self.output_path_for(&task_id);
        let status_file = self.status_path_for(&task_id);
        BackgroundTaskInfo {
            task_id,
            output_file,
            status_file,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Detached task registration mirrors persisted status fields and existing call sites"
    )]
    pub async fn register_detached_task(
        &self,
        info: &BackgroundTaskInfo,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
        pid: u32,
        started_at: &str,
        notify: bool,
        wake: bool,
    ) {
        let (notify, wake) = normalize_delivery(notify, wake);
        let status = TaskStatusFile {
            task_id: info.task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name,
            session_id: session_id.to_string(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            error: None,
            started_at: started_at.to_string(),
            completed_at: None,
            duration_secs: None,
            pid: Some(pid),
            // Detached processes outlive this server, so no in-process owner:
            // reconciliation must never clobber them.
            owner_pid: None,
            owner_instance: None,
            detached: true,
            notify,
            wake,
            progress: None,
            event_history: Vec::new(),
            stall_wake_seconds: None,
        };
        self.write_status_file(&info.status_file, &status).await;
        self.arm_elapsed_review(tool_name, &info.task_id);
        Self::publish_task_started_activity(
            &info.task_id,
            tool_name,
            status.display_name.as_deref(),
            session_id,
            notify,
        );
    }

    /// Spawn a background task
    ///
    /// The `execute_fn` receives the output file path and should write output there.
    /// It returns a TaskResult with exit code and optional error.
    pub async fn spawn<F, Fut>(
        &self,
        tool_name: &str,
        session_id: &str,
        execute_fn: F,
    ) -> BackgroundTaskInfo
    where
        F: FnOnce(PathBuf) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<TaskResult>> + Send,
    {
        self.spawn_with_notify(tool_name, None, session_id, true, true, execute_fn)
            .await
    }

    /// Spawn a background task with explicit notify flag
    pub async fn spawn_with_notify<F, Fut>(
        &self,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
        notify: bool,
        wake: bool,
        execute_fn: F,
    ) -> BackgroundTaskInfo
    where
        F: FnOnce(PathBuf) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<TaskResult>> + Send,
    {
        let runtime_activity = crate::runtime_activity::global()
            .enter_session(session_id)
            .await;
        let (notify, wake) = normalize_delivery(notify, wake);
        let task_id = Self::generate_task_id();
        let output_path = self.output_dir.join(format!("{}.output", task_id));
        let status_path = self.output_dir.join(format!("{}.status.json", task_id));
        let started_at_rfc3339 = chrono::Utc::now().to_rfc3339();
        // Own the live-map slot before the first Running snapshot: a caller
        // cancelled after it can no longer leave a Running file with no owner.
        let mut tasks = self.tasks.write().await;

        // Write initial status file
        let initial_status = TaskStatusFile {
            task_id: task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name: display_name.clone(),
            session_id: session_id.to_string(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            error: None,
            started_at: started_at_rfc3339.clone(),
            completed_at: None,
            duration_secs: None,
            pid: None,
            owner_pid: Some(std::process::id()),
            owner_instance: Some(model::process_instance_token().to_string()),
            detached: false,
            notify,
            wake,
            progress: None,
            event_history: Vec::new(),
            stall_wake_seconds: None,
        };
        if let Ok(json) = serde_json::to_string_pretty(&initial_status) {
            let _ = std::fs::write(&status_path, json);
        }
        Self::publish_task_started_activity(
            &task_id,
            tool_name,
            display_name.as_deref(),
            session_id,
            notify,
        );

        let output_path_clone = output_path.clone();
        let status_path_clone = status_path.clone();
        let task_id_clone = task_id.clone();
        let tool_name_owned = tool_name.to_string();
        let display_name_owned = display_name.clone();
        let session_id_owned = session_id.to_string();
        let started_at = Instant::now();
        let started_at_rfc3339_for_task = started_at_rfc3339.clone();
        let (delivery_flags_tx, delivery_flags_rx) = watch::channel((notify, wake));
        let status_updates = Arc::clone(&self.progress_updates);
        let held_deliveries = Arc::clone(&self.held_deliveries);
        let tasks_for_prune = Arc::clone(&self.tasks);

        // Spawn the background task
        let handle = tokio::spawn(runtime_activity.scope(async move {
            let result = execute_fn(output_path_clone.clone()).await;

            let duration_secs = started_at.elapsed().as_secs_f64();
            let (status, exit_code, error) = match &result {
                Ok(task_result) => {
                    let status = task_result.status.clone().unwrap_or_else(|| {
                        if task_result.error.is_some() {
                            BackgroundTaskStatus::Failed
                        } else {
                            BackgroundTaskStatus::Completed
                        }
                    });
                    (status, task_result.exit_code, task_result.error.clone())
                }
                Err(e) => (BackgroundTaskStatus::Failed, None, Some(e.to_string())),
            };

            let completion = tokio::spawn(async move {
                let status_guard = status_updates.lock().await;
                let (notify_flag, wake_flag) = *delivery_flags_rx.borrow();
                let prior_status = tokio::fs::read_to_string(&status_path_clone)
                    .await
                    .ok()
                    .and_then(|content| serde_json::from_str::<TaskStatusFile>(&content).ok());
                if prior_status
                    .as_ref()
                    .is_some_and(|status| status.status != BackgroundTaskStatus::Running)
                {
                    return;
                }
                let prior_progress = prior_status
                    .as_ref()
                    .and_then(|status| status.progress.clone());
                let prior_event_history = prior_status
                    .map(|status| status.event_history)
                    .unwrap_or_default();

                // Update status file
                let mut final_status = TaskStatusFile {
                    task_id: task_id_clone.clone(),
                    tool_name: tool_name_owned.clone(),
                    display_name: display_name_owned.clone(),
                    session_id: session_id_owned.clone(),
                    status: status.clone(),
                    exit_code,
                    error: error.clone(),
                    started_at: started_at_rfc3339_for_task,
                    completed_at: Some(chrono::Utc::now().to_rfc3339()),
                    duration_secs: Some(duration_secs),
                    pid: None,
                    owner_pid: Some(std::process::id()),
                    owner_instance: Some(model::process_instance_token().to_string()),
                    detached: false,
                    notify: notify_flag,
                    wake: wake_flag,
                    progress: prior_progress,
                    event_history: prior_event_history,
                    stall_wake_seconds: None,
                };
                push_task_event(
                    &mut final_status,
                    terminal_event_record(status.clone(), exit_code, error.as_deref()),
                );
                let published_wake = held_wake(&held_deliveries, &final_status, wake_flag);
                if let Ok(json) = serde_json::to_string_pretty(&final_status) {
                    replace_file(&status_path_clone, json).await;
                }

                drop(status_guard);

                // Read output preview for notification
                let output_preview = tokio::fs::read_to_string(&output_path_clone)
                    .await
                    .map(|s| {
                        if s.len() > 500 {
                            format!("{}...", crate::util::truncate_str(&s, 500))
                        } else {
                            s
                        }
                    })
                    .unwrap_or_default();

                // Drop this task from the live map only after its terminal status is
                // persisted: "in the live map while the status file says Running"
                // must mean "a task future is actually executing", which the
                // run_plan duplicate-driver guard and self-dev build reconciliation
                // rely on. Whoever removes the entry delivers the completion; a
                // cancel or reload that removed it first owns delivery instead.
                // Hold the map through publication so a reload cannot drain the
                // task between the claim and the event.
                let mut tasks = tasks_for_prune.write().await;
                if tasks.remove(&task_id_clone).is_some() {
                    Bus::global().publish(BusEvent::BackgroundTaskCompleted(
                        BackgroundTaskCompleted {
                            task_id: task_id_clone,
                            tool_name: tool_name_owned,
                            display_name: display_name_owned,
                            session_id: session_id_owned,
                            status,
                            exit_code,
                            output_preview,
                            output_file: output_path_clone,
                            duration_secs,
                            notify: notify_flag,
                            wake: published_wake,
                        },
                    ));
                }
            });
            if let Err(error) = completion.await {
                crate::logging::warn(&format!(
                    "Background completion transaction failed: {error}"
                ));
            }
            result
        }));

        // Track the running task
        let running_task = RunningTask {
            task_id: task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name,
            session_id: session_id.to_string(),
            status_path: status_path.clone(),
            started_at,
            started_at_rfc3339,
            delivery_flags: delivery_flags_tx,
            handle,
            handoff: None,
        };

        tasks.insert(task_id.clone(), running_task);
        drop(tasks);
        self.arm_elapsed_review(tool_name, &task_id);

        BackgroundTaskInfo {
            task_id,
            output_file: output_path,
            status_file: status_path,
        }
    }

    /// Adopt an already-spawned task as a background task.
    /// Used when the user moves a currently-executing tool to background via Alt+B.
    /// The `handle` is an already-running tokio task; we just register it for tracking
    /// and wire up completion notifications.
    pub async fn adopt(
        &self,
        tool_name: &str,
        session_id: &str,
        handle: JoinHandle<Result<jcode_tool_types::ToolOutput>>,
    ) -> BackgroundTaskInfo {
        self.adopt_with_options(tool_name, None, session_id, true, true, handle)
            .await
    }

    /// Adopt an already-spawned task as a background task, with explicit display
    /// name and delivery flags. Used both for user-initiated handoff (Alt+B) and
    /// for promoting a foreground command that exceeded its timeout but is still
    /// running, so it keeps running and surfaces as a background-task card.
    pub async fn adopt_with_options(
        &self,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
        notify: bool,
        wake: bool,
        handle: JoinHandle<Result<jcode_tool_types::ToolOutput>>,
    ) -> BackgroundTaskInfo {
        self.adopt_handoff(
            None,
            tool_name,
            display_name,
            session_id,
            notify,
            wake,
            handle,
        )
        .await
    }

    /// [`Self::adopt_with_options`] for a call run inside `handoff`'s scope:
    /// the call learns it was adopted, and cancelling the task also stops the
    /// detached child it waits on.
    #[expect(
        clippy::too_many_arguments,
        reason = "adopt_with_options plus the call's handoff state"
    )]
    pub async fn adopt_handoff(
        &self,
        handoff: Option<Arc<ToolHandoff>>,
        tool_name: &str,
        display_name: Option<String>,
        session_id: &str,
        notify: bool,
        wake: bool,
        handle: JoinHandle<Result<jcode_tool_types::ToolOutput>>,
    ) -> BackgroundTaskInfo {
        if let Some(handoff) = &handoff {
            handoff
                .handed_off
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let mut handle = model::AbortAdoptedTask(handle);
        // Reserve before the foreground caller can release its turn/tool guard.
        let runtime_activity = crate::runtime_activity::global()
            .enter_session(session_id)
            .await;
        let (notify, wake) = normalize_delivery(notify, wake);
        let task_id = Self::generate_task_id();
        let output_path = self.output_dir.join(format!("{}.output", task_id));
        let status_path = self.output_dir.join(format!("{}.status.json", task_id));
        // As in `spawn_with_notify`: own the slot before any Running snapshot.
        let mut tasks = self.tasks.write().await;

        // Retain an output artifact before publishing the running task or
        // returning its ID. It links to the file a shell writes as it runs,
        // so the task shows live output; other work buffers its output until
        // completion, when the wrapper below replaces this file. Create it
        // before spawning that wrapper so a fast completion cannot be truncated.
        let mut live_output = handoff
            .as_ref()
            .map(|handoff| lock_ignoring_poison(&handoff.output));
        let first_source = live_output
            .as_ref()
            .and_then(|output| output.sources.first());
        if first_source.is_none_or(|live| std::fs::hard_link(live, &output_path).is_err()) {
            let _ = std::fs::write(&output_path, "");
        }
        if let Some(output) = live_output.as_mut() {
            output.adopted = Some(output_path.clone());
        }
        drop(live_output);

        let initial_status = TaskStatusFile {
            task_id: task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name: display_name.clone(),
            session_id: session_id.to_string(),
            status: BackgroundTaskStatus::Running,
            exit_code: None,
            error: None,
            started_at: chrono::Utc::now().to_rfc3339(),
            completed_at: None,
            duration_secs: None,
            pid: None,
            owner_pid: Some(std::process::id()),
            owner_instance: Some(model::process_instance_token().to_string()),
            detached: false,
            notify,
            wake,
            progress: None,
            event_history: Vec::new(),
            stall_wake_seconds: None,
        };
        if let Ok(json) = serde_json::to_string_pretty(&initial_status) {
            let _ = std::fs::write(&status_path, json);
        }
        Self::publish_task_started_activity(
            &task_id,
            tool_name,
            display_name.as_deref(),
            session_id,
            notify,
        );

        let output_path_clone = output_path.clone();
        let status_path_clone = status_path.clone();
        let task_id_clone = task_id.clone();
        let tool_name_owned = tool_name.to_string();
        let session_id_owned = session_id.to_string();
        let started_at = Instant::now();
        let started_at_rfc3339 = initial_status.started_at.clone();
        let display_name_owned = initial_status.display_name.clone();
        let (delivery_flags_tx, delivery_flags_rx) = watch::channel((notify, wake));
        let status_updates = Arc::clone(&self.progress_updates);
        let held_deliveries = Arc::clone(&self.held_deliveries);
        let tasks_for_prune = Arc::clone(&self.tasks);
        let wrapper_handle = tokio::spawn(runtime_activity.scope(async move {
            let tool_result = (&mut handle.0).await;
            let duration_secs = started_at.elapsed().as_secs_f64();

            // A shell reports a nonzero or missing (signal) exit in `exit_code`
            // metadata; other tools (e.g. `bg` reporting someone else's failed
            // task) must not. `Some(None)`: no valid exit code.
            let failed_exit = |output: &jcode_tool_types::ToolOutput| {
                (tool_name_owned == "bash").then_some(())?;
                let value = output.metadata.as_ref()?.get("exit_code")?;
                (value.as_i64() != Some(0))
                    .then(|| value.as_i64().and_then(|code| i32::try_from(code).ok()))
            };
            let (status, exit_code, error, output_text) = match tool_result {
                Ok(Ok(output)) => match failed_exit(&output) {
                    Some(code) => (
                        BackgroundTaskStatus::Failed,
                        code,
                        Some(code.map_or_else(
                            || "Command terminated without a valid exit code".to_string(),
                            |code| format!("Command exited with code {code}"),
                        )),
                        output.output,
                    ),
                    None => (
                        BackgroundTaskStatus::Completed,
                        Some(0),
                        None,
                        output.output,
                    ),
                },
                Ok(Err(e)) => (
                    BackgroundTaskStatus::Failed,
                    None,
                    Some(e.to_string()),
                    e.to_string(),
                ),
                Err(e) => (
                    BackgroundTaskStatus::Failed,
                    None,
                    Some(e.to_string()),
                    format!("Task panicked: {}", e),
                ),
            };

            let status_for_commit = status.clone();
            let error_for_commit = error.clone();
            let completion = tokio::spawn(async move {
                let status = status_for_commit;
                let error = error_for_commit;
                let status_guard = status_updates.lock().await;
                // Keep output replacement and terminal publication in the same owned job.
                replace_file(&output_path_clone, &output_text).await;
                let (notify_flag, wake_flag) = *delivery_flags_rx.borrow();
                let prior_status = tokio::fs::read_to_string(&status_path_clone)
                    .await
                    .ok()
                    .and_then(|content| serde_json::from_str::<TaskStatusFile>(&content).ok());
                if prior_status
                    .as_ref()
                    .is_some_and(|status| status.status != BackgroundTaskStatus::Running)
                {
                    return;
                }
                let prior_progress = prior_status
                    .as_ref()
                    .and_then(|status| status.progress.clone());
                let prior_event_history = prior_status
                    .map(|status| status.event_history)
                    .unwrap_or_default();

                let mut final_status = TaskStatusFile {
                    task_id: task_id_clone.clone(),
                    tool_name: tool_name_owned.clone(),
                    display_name: display_name_owned.clone(),
                    session_id: session_id_owned.clone(),
                    status: status.clone(),
                    exit_code,
                    error: error.clone(),
                    started_at: started_at_rfc3339,
                    completed_at: Some(chrono::Utc::now().to_rfc3339()),
                    duration_secs: Some(duration_secs),
                    pid: None,
                    owner_pid: Some(std::process::id()),
                    owner_instance: Some(model::process_instance_token().to_string()),
                    detached: false,
                    notify: notify_flag,
                    wake: wake_flag,
                    progress: prior_progress,
                    event_history: prior_event_history,
                    stall_wake_seconds: None,
                };
                push_task_event(
                    &mut final_status,
                    terminal_event_record(status.clone(), exit_code, error.as_deref()),
                );
                let published_wake = held_wake(&held_deliveries, &final_status, wake_flag);
                if let Ok(json) = serde_json::to_string_pretty(&final_status) {
                    replace_file(&status_path_clone, json).await;
                }

                drop(status_guard);

                let output_preview = if output_text.len() > 500 {
                    format!("{}...", crate::util::truncate_str(&output_text, 500))
                } else {
                    output_text
                };

                // Same claim as `spawn_with_notify`: the remover delivers.
                let mut tasks = tasks_for_prune.write().await;
                if tasks.remove(&task_id_clone).is_some() {
                    Bus::global().publish(BusEvent::BackgroundTaskCompleted(
                        BackgroundTaskCompleted {
                            task_id: task_id_clone,
                            tool_name: tool_name_owned,
                            display_name: display_name_owned,
                            session_id: session_id_owned,
                            status: status.clone(),
                            exit_code,
                            output_preview,
                            output_file: output_path_clone,
                            duration_secs,
                            notify: notify_flag,
                            wake: published_wake,
                        },
                    ));
                }
            });
            if let Err(error) = completion.await {
                crate::logging::warn(&format!(
                    "Background completion transaction failed: {error}"
                ));
            }
            Ok(TaskResult {
                exit_code,
                error,
                status: Some(status),
            })
        }));

        let running_task = RunningTask {
            task_id: task_id.clone(),
            tool_name: tool_name.to_string(),
            display_name: None,
            session_id: session_id.to_string(),
            status_path: status_path.clone(),
            started_at,
            started_at_rfc3339: initial_status.started_at.clone(),
            delivery_flags: delivery_flags_tx,
            handle: wrapper_handle,
            handoff,
        };

        tasks.insert(task_id.clone(), running_task);
        drop(tasks);
        self.arm_elapsed_review(tool_name, &task_id);

        BackgroundTaskInfo {
            task_id,
            output_file: output_path,
            status_file: status_path,
        }
    }

    /// Periodic maintenance pass: reconcile tasks that may still be running
    /// and return the number of status files on disk.
    ///
    /// `list` opens, parses and reconciles every status file through tokio's
    /// blocking pool, which costs several thread wakeups per file, and the
    /// task directory keeps thousands of finished tasks. A once-a-minute
    /// caller (the runtime memory heartbeat) made that the server's largest
    /// source of idle wakeups. This lists the directory in one blocking call
    /// and only reads files not yet seen in a terminal state, so a quiet
    /// server reads nothing after the first pass.
    ///
    /// Reconciliation is kept because it is what finalizes a detached task,
    /// and publishes its completion, when the task outlived the server that
    /// started it and no one is waiting on it. The count is by file
    /// extension, so an unparseable status file is included.
    pub async fn sweep(&self) -> usize {
        let dir = self.output_dir.clone();
        let paths = tokio::task::spawn_blocking(move || {
            std::fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.extension().is_some_and(|e| e == "json"))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default();

        let pending: Vec<PathBuf> = {
            let mut settled = self.settled.lock().await;
            // Drop entries for files that were cleaned up.
            if settled.len() > paths.len() {
                let present: std::collections::HashSet<&PathBuf> = paths.iter().collect();
                settled.retain(|path| present.contains(path));
            }
            paths
                .iter()
                .filter(|path| !settled.contains(*path))
                .cloned()
                .collect()
        };

        for path in pending {
            let Some(status) = self.read_status_file(&path).await else {
                continue;
            };
            let status = self.finalize_detached_status_if_needed(status, &path).await;
            let status = self.finalize_orphaned_status_if_needed(status, &path).await;
            if status.status != BackgroundTaskStatus::Running {
                self.settled.lock().await.insert(path);
            }
        }

        paths.len()
    }

    /// List all tasks (both running and completed from disk)
    pub async fn list(&self) -> Vec<TaskStatusFile> {
        let mut results = Vec::new();

        // Read all status files from disk
        if let Ok(mut entries) = fs::read_dir(&self.output_dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();
                if path.extension().map(|e| e == "json").unwrap_or(false)
                    && let Some(status) = self.read_status_file(&path).await
                {
                    let reconciled = self.finalize_detached_status_if_needed(status, &path).await;
                    let reconciled = self
                        .finalize_orphaned_status_if_needed(reconciled, &path)
                        .await;
                    results.push(reconciled);
                }
            }
        }

        // Sort by task_id (which includes timestamp)
        results.sort_by(|a, b| b.task_id.cmp(&a.task_id));
        results
    }

    /// Get status of a specific task
    pub async fn status(&self, task_id: &str) -> Option<TaskStatusFile> {
        let status_path = self.status_path_for(task_id);
        let status = self.read_status_file(&status_path).await?;
        let status = self
            .finalize_detached_status_if_needed(status, &status_path)
            .await;
        Some(
            self.finalize_orphaned_status_if_needed(status, &status_path)
                .await,
        )
    }

    /// Best-effort synchronous check for whether a task is still live in this process.
    pub fn is_live_task(&self, task_id: &str) -> bool {
        let Ok(tasks) = self.tasks.try_read() else {
            return false;
        };
        tasks.contains_key(task_id)
    }

    /// Get full output of a task
    pub async fn output(&self, task_id: &str) -> Option<String> {
        let output_path = self.output_path_for(task_id);
        fs::read_to_string(&output_path).await.ok()
    }

    /// Wait for a task to finish, emit progress, or reach the caller's maximum wait.
    ///
    /// This combines bus-driven wakeups with a light periodic status reconciliation so
    /// detached tasks, missed broadcast messages, or crash/reload edges still return no
    /// later than `max_wait` and can notice completion without active polling by the agent.
    pub async fn wait(
        &self,
        task_id: &str,
        max_wait: Duration,
        return_on_progress: bool,
    ) -> Option<BackgroundTaskWaitResult> {
        let mut bus_rx = Bus::global().subscribe();
        let initial = self.status(task_id).await?;
        if initial.status != BackgroundTaskStatus::Running {
            return Some(BackgroundTaskWaitResult {
                reason: BackgroundTaskWaitReason::AlreadyFinished,
                task: initial,
                progress_event: None,
                event_record: None,
            });
        }
        if max_wait.is_zero() {
            return Some(BackgroundTaskWaitResult {
                reason: BackgroundTaskWaitReason::Timeout,
                task: initial,
                progress_event: None,
                event_record: None,
            });
        }

        let mut last_progress = initial.progress.clone();
        let deadline = TokioInstant::now() + max_wait;
        let timeout = tokio::time::sleep_until(deadline);
        tokio::pin!(timeout);
        let mut poll = tokio::time::interval(Duration::from_secs(1));
        poll.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = &mut timeout => {
                    let task = self.status(task_id).await?;
                    let reason = if task.status == BackgroundTaskStatus::Running {
                        BackgroundTaskWaitReason::Timeout
                    } else {
                        BackgroundTaskWaitReason::Finished
                    };
                    return Some(BackgroundTaskWaitResult {
                        reason,
                        task,
                        progress_event: None,
                        event_record: None,
                    });
                }
                _ = poll.tick() => {
                    let task = self.status(task_id).await?;
                    if task.status != BackgroundTaskStatus::Running {
                        return Some(BackgroundTaskWaitResult {
                            reason: BackgroundTaskWaitReason::Finished,
                            task,
                            progress_event: None,
                            event_record: None,
                        });
                    }
                    if return_on_progress && task.progress != last_progress {
                        let event_record = task.event_history.last().cloned();
                        return Some(BackgroundTaskWaitResult {
                            reason: progress_wait_reason(event_record.as_ref()),
                            progress_event: None,
                            task,
                            event_record,
                        });
                    }
                    last_progress = task.progress.clone();
                }
                event = bus_rx.recv() => {
                    match event {
                        Ok(BusEvent::BackgroundTaskCompleted(event)) if event.task_id == task_id => {
                            let task = self.status(task_id).await?;
                            return Some(BackgroundTaskWaitResult {
                                reason: BackgroundTaskWaitReason::Finished,
                                task,
                                progress_event: None,
                                event_record: None,
                            });
                        }
                        Ok(BusEvent::BackgroundTaskProgress(event)) if event.task_id == task_id => {
                            if return_on_progress {
                                let task = self.status(task_id).await?;
                                let event_record = task.event_history.last().cloned();
                                return Some(BackgroundTaskWaitResult {
                                    reason: progress_wait_reason(event_record.as_ref()),
                                    task,
                                    progress_event: Some(event),
                                    event_record,
                                });
                            }
                        }
                        Ok(BusEvent::BackgroundTaskStalled(event)) if event.task_id == task_id => {
                            // A stall is always worth returning: the caller
                            // should decide whether to keep waiting or act.
                            let task = self.status(task_id).await?;
                            return Some(BackgroundTaskWaitResult {
                                reason: BackgroundTaskWaitReason::Stalled,
                                task,
                                progress_event: None,
                                event_record: None,
                            });
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let task = self.status(task_id).await?;
                            if task.status != BackgroundTaskStatus::Running {
                                return Some(BackgroundTaskWaitResult {
                                    reason: BackgroundTaskWaitReason::Finished,
                                    task,
                                    progress_event: None,
                                    event_record: None,
                                });
                            }
                            if return_on_progress && task.progress != last_progress {
                                let event_record = task.event_history.last().cloned();
                                return Some(BackgroundTaskWaitResult {
                                    reason: progress_wait_reason(event_record.as_ref()),
                                    progress_event: None,
                                    task,
                                    event_record,
                                });
                            }
                            last_progress = task.progress.clone();
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            let task = self.status(task_id).await?;
                            let reason = if task.status == BackgroundTaskStatus::Running {
                                BackgroundTaskWaitReason::Timeout
                            } else {
                                BackgroundTaskWaitReason::Finished
                            };
                            return Some(BackgroundTaskWaitResult {
                                reason,
                                task,
                                progress_event: None,
                                event_record: None,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// Update progress for an existing background task.
    pub async fn update_progress(
        &self,
        task_id: &str,
        progress: BackgroundTaskProgress,
    ) -> Result<Option<TaskStatusFile>> {
        self.update_progress_with_event_kind(task_id, progress, BackgroundTaskEventKind::Progress)
            .await
    }

    /// Record an explicit checkpoint for an existing background task.
    pub async fn update_checkpoint(
        &self,
        task_id: &str,
        progress: BackgroundTaskProgress,
    ) -> Result<Option<TaskStatusFile>> {
        self.update_progress_with_event_kind(task_id, progress, BackgroundTaskEventKind::Checkpoint)
            .await
    }

    async fn update_progress_with_event_kind(
        &self,
        task_id: &str,
        progress: BackgroundTaskProgress,
        event_kind: BackgroundTaskEventKind,
    ) -> Result<Option<TaskStatusFile>> {
        let owner = self.clone();
        let task_id = task_id.to_owned();
        tokio::spawn(async move {
            owner
                .update_progress_with_event_kind_owned(&task_id, progress, event_kind)
                .await
        })
        .await?
    }

    /// How often a stall watchdog samples output size and progress state.
    const STALL_POLL_INTERVAL: Duration = Duration::from_secs(5);
    /// Minimum accepted stall window, to keep watchdogs from spamming wakes.
    pub const MIN_STALL_WAKE_SECONDS: u64 = 30;

    /// Update delivery behavior for an existing background task.
    ///
    /// This supports retroactively enabling notify/wake after the task was already started.
    pub async fn update_delivery(
        &self,
        task_id: &str,
        notify: bool,
        wake: bool,
    ) -> Result<Option<TaskStatusFile>> {
        let owner = self.clone();
        let task_id = task_id.to_owned();
        tokio::spawn(async move { owner.update_delivery_owned(&task_id, notify, wake).await })
            .await?
    }

    /// Hold model delivery of a running task's completion while a foreground
    /// `bg wait` in the task's own session owns its result. False when there
    /// is nothing to hold. The hold lives only in this process's memory.
    pub async fn hold_delivery(&self, task_id: &str, session_id: &str) -> bool {
        let _status_guard = self.progress_updates.lock().await;
        let status_path = self.status_path_for(task_id);
        let Some(status) = self.read_status_file(&status_path).await else {
            return false;
        };
        if status.status != BackgroundTaskStatus::Running
            || !status.wake
            || status.session_id != session_id
        {
            return false;
        }
        let mut held = self
            .held_deliveries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if held.contains_key(task_id) {
            return false;
        }
        held.insert(task_id.to_string(), None);
        true
    }

    /// End a [`Self::hold_delivery`]. A completion that would have woken the
    /// model went out without waking it during the hold; `deliver` publishes
    /// it to the model now, for a waiter that ends without returning it. A
    /// requested stop never woke the model, so it stays passive.
    pub fn held_completion(&self, task_id: &str) -> Option<TaskStatusFile> {
        lock_ignoring_poison(&self.held_deliveries)
            .get(task_id)
            .cloned()
            .flatten()
    }

    pub async fn release_delivery(&self, task_id: &str, deliver: bool) -> Option<TaskStatusFile> {
        let _status_guard = self.progress_updates.lock().await;
        let disk = self.read_status_file(&self.status_path_for(task_id)).await;
        let completion = self.held_completion(task_id);
        let status = match (&completion, disk) {
            (Some(status), _) => status.clone(),
            (None, Some(status)) => status,
            (None, None) => return None,
        };
        let event = if deliver && completion.is_some() {
            Some(self.completion_event(&status, true).await)
        } else {
            None
        };
        lock_ignoring_poison(&self.held_deliveries).remove(task_id);
        if let Some(event) = event {
            Bus::global().publish(BusEvent::BackgroundTaskCompleted(event));
        }
        Some(status)
    }

    /// Read immutable task ownership without settling it or publishing completion.
    pub async fn task_belongs_to_session(&self, task_id: &str, session_id: &str) -> bool {
        if std::path::Path::new(task_id)
            .file_name()
            .and_then(|name| name.to_str())
            != Some(task_id)
        {
            return false;
        }
        let _status_guard = self.progress_updates.lock().await;
        self.read_status_file(&self.status_path_for(task_id))
            .await
            .is_some_and(|status| status.session_id == session_id)
    }

    pub async fn cancel_for_session(&self, task_id: &str, session_id: &str) -> Result<bool> {
        anyhow::ensure!(
            self.task_belongs_to_session(task_id, session_id).await,
            "No background task {task_id} in this session"
        );
        self.cancel(task_id).await
    }

    /// Cancel a running task
    pub async fn cancel(&self, task_id: &str) -> Result<bool> {
        self.cancel_with_grace(task_id, std::time::Duration::from_millis(400))
            .await
    }

    /// Cancel a running task, allowing detached processes a configurable grace period
    /// between TERM and KILL on Unix.
    pub async fn cancel_with_grace(
        &self,
        task_id: &str,
        graceful_timeout: std::time::Duration,
    ) -> Result<bool> {
        let owner = self.clone();
        let task_id = task_id.to_owned();
        tokio::spawn(async move {
            owner
                .cancel_with_grace_owned(&task_id, graceful_timeout)
                .await
        })
        .await?
    }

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

    /// Publish a settled task's completion. Like Claude Code's TaskStop, a
    /// stop someone asked for passes `wake: false` so it never wakes the model.
    async fn completion_event(
        &self,
        status: &TaskStatusFile,
        wake: bool,
    ) -> BackgroundTaskCompleted {
        let output_file = self.output_path_for(&status.task_id);
        let output = fs::read_to_string(&output_file).await.unwrap_or_default();
        let output = if output.is_empty() {
            status.error.as_deref().unwrap_or_default()
        } else {
            &output
        };
        let output_preview = if output.len() > 500 {
            format!("{}...", crate::util::truncate_str(output, 500))
        } else {
            output.to_string()
        };
        BackgroundTaskCompleted {
            task_id: status.task_id.clone(),
            tool_name: status.tool_name.clone(),
            display_name: status.display_name.clone(),
            session_id: status.session_id.clone(),
            status: status.status.clone(),
            exit_code: status.exit_code,
            output_preview,
            output_file,
            duration_secs: status.duration_secs.unwrap_or_default(),
            notify: status.notify,
            wake,
        }
    }

    async fn publish_completion(&self, status: &TaskStatusFile, wake: bool) {
        let mut event = self.completion_event(status, wake).await;
        event.wake = held_wake(&self.held_deliveries, status, wake);
        Bus::global().publish(BusEvent::BackgroundTaskCompleted(event));
    }

    /// Best-effort synchronous snapshot of currently running tasks.
    /// This avoids async calls in render paths.
    pub fn running_snapshot(&self) -> (usize, Vec<String>, Option<RunningBackgroundProgress>) {
        let Ok(tasks) = self.tasks.try_read() else {
            return (0, Vec::new(), None);
        };

        let mut rows: Vec<RunningBackgroundProgress> = Vec::new();
        for task in tasks.values() {
            let status = std::fs::read_to_string(&task.status_path)
                .ok()
                .and_then(|content| serde_json::from_str::<TaskStatusFile>(&content).ok());
            let progress = status.as_ref().and_then(|status| status.progress.clone());
            let label = status
                .as_ref()
                .and_then(|status| status.display_name.clone())
                .or_else(|| task.display_name.clone())
                .unwrap_or_else(|| task.tool_name.clone());

            rows.push(RunningBackgroundProgress {
                task_id: task.task_id.clone(),
                tool_name: task.tool_name.clone(),
                label,
                detail: progress.map(|progress| format_progress_display(&progress, 10)),
            });
        }

        rows.sort_by(|a, b| b.task_id.cmp(&a.task_id));
        let latest = rows.iter().find(|row| row.detail.is_some()).cloned();

        (
            tasks.len(),
            rows.iter().map(|row| row.label.clone()).collect(),
            latest,
        )
    }

    /// Best-effort synchronous lookup of detached tasks that are still running
    /// for a specific session.
    ///
    /// This is primarily used during self-dev reload recovery, where the new
    /// process needs to remind the agent that a previous `bash` command was
    /// persisted into the background instead of being interrupted.
    pub fn persisted_detached_running_tasks_for_session(
        &self,
        session_id: &str,
    ) -> Vec<TaskStatusFile> {
        // The task directory accumulates thousands of status files and every
        // History bootstrap asks this question, so a reconnect storm re-read,
        // re-parsed, and re-stat'ed all of them per client. Keep one index of
        // running detached tasks, rebuilt only when the directory changes
        // (its mtime moves when a status file is created, renamed, or removed;
        // status files are replaced atomically) or after a short TTL.
        struct Index {
            dir_mtime: Option<std::time::SystemTime>,
            built_at: Instant,
            running: Vec<TaskStatusFile>,
        }
        static INDEX: std::sync::LazyLock<std::sync::Mutex<Option<Index>>> =
            std::sync::LazyLock::new(Default::default);
        // New tasks create a status file (moving the dir mtime), and tasks that
        // finished are dropped below by the pid liveness filter, so the TTL
        // only bounds exotic in-place edits. Keep it long enough that the index
        // prewarmed at server start covers a whole reconnect storm.
        const TTL: std::time::Duration = std::time::Duration::from_secs(30);

        let dir_mtime = std::fs::metadata(&self.output_dir)
            .and_then(|meta| meta.modified())
            .ok();
        let mut guard = INDEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let fresh = guard.as_ref().is_some_and(|index| {
            index.dir_mtime.is_some()
                && index.dir_mtime == dir_mtime
                && index.built_at.elapsed() < TTL
        });
        if !fresh {
            let mut running = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&self.output_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                        continue;
                    }
                    let Some(status) = std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|content| serde_json::from_str::<TaskStatusFile>(&content).ok())
                    else {
                        continue;
                    };
                    if status.status == BackgroundTaskStatus::Running && status.detached {
                        running.push(status);
                    }
                }
            }
            *guard = Some(Index {
                dir_mtime,
                built_at: Instant::now(),
                running,
            });
        }
        let mut matches: Vec<TaskStatusFile> = guard
            .as_ref()
            .map(|index| {
                index
                    .running
                    .iter()
                    .filter(|status| status.session_id == session_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        drop(guard);
        matches.retain(|status| status.pid.is_some_and(crate::platform::is_process_running));

        matches.sort_by(|a, b| a.task_id.cmp(&b.task_id));
        matches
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
