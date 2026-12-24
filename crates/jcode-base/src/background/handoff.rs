// Purpose: Track handoff requests, process groups and live shell output in a task-local scope.
// Invariants: Remove tracked process groups on drop and attach only the first source to the visible log.
// Outbound module/file tree:
// crates/jcode-base/src/background/handoff.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/background/handoff.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/adopted_output_tests.rs
// ├── crates/jcode-base/src/background/adoption.rs
// ├── crates/jcode-base/src/background/cancellation.rs
// ├── crates/jcode-base/src/background/cleanup.rs
// ├── crates/jcode-base/src/background/delivery.rs
// ├── crates/jcode-base/src/background/live_output_tests.rs
// ├── crates/jcode-base/src/background/model.rs
// └── crates/jcode-base/src/background/tests/cancellation.rs
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Shared by a tool runner and the call it may later move into a background
/// task (Alt+B or the foreground budget). The handoff happens after the call
/// started, so the call reads it through a task-local set by [`Self::scope`].
#[derive(Default)]
pub struct ToolHandoff {
    requested: std::sync::OnceLock<jcode_agent_runtime::InterruptSignal>,
    pub(super) handed_off: std::sync::atomic::AtomicBool,
    /// Process groups the call runs (a batch runs several shells).
    pids: std::sync::Mutex<std::collections::HashSet<u32>>,
    /// Files the call's shells write as they run, and the adopting task's
    /// output once adopted. One lock orders adoption against a shell that
    /// starts at the same moment.
    pub(super) output: std::sync::Mutex<HandoffOutput>,
    held: std::sync::Mutex<HeldTime>,
}

/// How long the call waited for a person, in waits that may overlap.
#[derive(Default)]
struct HeldTime {
    open: usize,
    since: Option<tokio::time::Instant>,
    total: Duration,
}

/// A wait for a person, open until dropped.
pub struct HandoffHold(Arc<ToolHandoff>);

impl Drop for HandoffHold {
    fn drop(&mut self) {
        let mut held = lock_ignoring_poison(&self.0.held);
        held.open -= 1;
        if held.open == 0
            && let Some(since) = held.since.take()
        {
            held.total += since.elapsed();
        }
    }
}

#[derive(Default)]
pub(super) struct HandoffOutput {
    /// Each shell reads its own file to build its result, so cleanup keeps
    /// every one while the task runs. The first is the one shown live.
    pub(super) sources: Vec<PathBuf>,
    pub(super) adopted: Option<PathBuf>,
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

pub(super) fn lock_ignoring_poison<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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

    /// The running call waits for a person until the guard drops: that time is
    /// not the tool's, so it does not count toward the foreground budget.
    pub fn hold_current() -> Option<HandoffHold> {
        let owner = Self::current_owner()?;
        let mut held = lock_ignoring_poison(&owner.held);
        held.open += 1;
        held.since.get_or_insert_with(tokio::time::Instant::now);
        drop(held);
        Some(HandoffHold(owner))
    }

    /// Resolves once the call itself has used up `budget`.
    pub async fn budget_elapsed(&self, budget: Duration) {
        let started = tokio::time::Instant::now();
        loop {
            let held = {
                let held = lock_ignoring_poison(&self.held);
                held.total + held.since.map_or(Duration::ZERO, |since| since.elapsed())
            };
            let left = (budget + held).saturating_sub(started.elapsed());
            if left.is_zero() {
                return;
            }
            // While a wait is open the rest of the budget stays the same.
            tokio::time::sleep(left.max(Duration::from_millis(20))).await;
        }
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

    pub(super) fn output_sources(&self) -> Vec<PathBuf> {
        lock_ignoring_poison(&self.output).sources.clone()
    }

    pub(super) fn pids(&self) -> Vec<u32> {
        lock_ignoring_poison(&self.pids).iter().copied().collect()
    }
}
