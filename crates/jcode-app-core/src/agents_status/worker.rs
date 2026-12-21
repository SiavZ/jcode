// Purpose: Record agent turn, tool, todo and wait events into the shared status tracker and post debounced snapshots to the mobile agents status endpoint.
// Invariants: Does nothing when mobile push is disabled, never blocks a turn, suppresses posting when no devices are registered and derives a sanitized stable host id.
// Outbound module/file tree:
// crates/jcode-app-core/src/agents_status/worker.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── external: serde [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

static TRACKER: Mutex<Option<Tracker>> = Mutex::new(None);
static WAKE: OnceLock<tokio::sync::Notify> = OnceLock::new();
static WORKER_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn with_tracker(f: impl FnOnce(&mut Tracker, Instant)) {
    if !crate::mobile_push::enabled() {
        return;
    }
    let mut guard = TRACKER.lock().unwrap_or_else(|p| p.into_inner());
    f(guard.get_or_insert_with(Tracker::default), Instant::now());
    drop(guard);
    ensure_worker();
    WAKE.get_or_init(tokio::sync::Notify::new).notify_one();
}

pub fn turn_started(session_id: &str, title: &str) {
    with_tracker(|t, now| t.turn_started(session_id, title, now));
}

/// The plan is seeded on turn start and updated as todos change. Reuse its
/// title for the push rather than reading the plan under the agent lock.
pub(crate) fn plan_title(session_id: &str) -> Option<String> {
    let tracker = TRACKER.lock().unwrap_or_else(|p| p.into_inner());
    tracker.as_ref()?.plans.get(session_id)?.0.clone()
}

pub fn mark_worker(session_id: &str) {
    with_tracker(|t, now| t.mark_worker(session_id, now));
}
/// Refresh a session's plan name and todo progress from its saved todos.
pub fn todos_updated(session_id: &str, todos: &[jcode_task_types::TodoItem]) {
    if !crate::mobile_push::enabled() {
        return;
    }
    let plan = match crate::todo::load_plan(session_id) {
        Ok(plan) => plan,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot load plan for agents status session {session_id}: {error}"
            ));
            Default::default()
        }
    };
    let title = crate::todo::derive_session_title(todos, &plan);
    let progress = TodoProgress::from_items(todos);
    with_tracker(|t, now| t.plan_updated(session_id, title.as_deref(), progress, now));
}
/// Seed plan info from disk (turn start, after a restart).
pub fn load_plan_from_disk(session_id: &str) {
    if let Ok(todos) = crate::todo::load_todos(session_id) {
        todos_updated(session_id, &todos);
    }
}
pub fn tool_started(session_id: &str, tool: &str) {
    with_tracker(|t, now| t.tool_started(session_id, tool, now));
}
pub fn tool_done(session_id: &str) {
    with_tracker(|t, now| t.tool_done(session_id, now));
}
pub fn waiting(session_id: &str, detail: &str) {
    with_tracker(|t, now| t.waiting(session_id, detail, now));
}
pub fn turn_finished(session_id: &str, error: Option<&str>) {
    with_tracker(|t, now| t.turn_finished(session_id, error, now));
}
pub fn session_closed(session_id: &str) {
    with_tracker(|t, now| t.session_closed(session_id, now));
}

/// Stable host id: `[A-Za-z0-9_.:-]{1,64}`, from /etc/machine-id or hostname.
pub fn host_id() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(|| {
        let raw = ["/etc/machine-id", "/var/lib/dbus/machine-id"]
            .iter()
            .find_map(|p| host_source(std::fs::read_to_string(p), p))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| host_source(jcode_env::var("HOSTNAME"), "HOSTNAME"))
            .or_else(|| host_source(std::fs::read_to_string("/etc/hostname"), "/etc/hostname"))
            .or_else(|| host_source(jcode_env::var("COMPUTERNAME"), "COMPUTERNAME"))
            .unwrap_or_else(|| "jcode-host".to_string());
        sanitize_host(&raw)
    })
}

// Missing platform-specific identity sources are expected. Log failures at debug
// level and continue to the next source, keeping host reporting best-effort.
pub(super) fn host_source(
    result: Result<String, impl std::fmt::Display>,
    source: &str,
) -> Option<String> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            crate::logging::debug(&format!(
                "host identity source {source} unavailable: {error}"
            ));
            None
        }
    }
}

pub fn sanitize_host(raw: &str) -> String {
    let s: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-') {
                c
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    if s.is_empty() { "jcode-host".into() } else { s }
}

fn ensure_worker() {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if WORKER_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    handle.spawn(worker());
}

async fn worker() {
    let wake = WAKE.get_or_init(tokio::sync::Notify::new);
    loop {
        let due = TRACKER
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(Tracker::next_due);
        match due {
            Some(due) => {
                let sleep = tokio::time::sleep_until(tokio::time::Instant::from_std(due));
                tokio::select! { _ = sleep => {}, _ = wake.notified() => continue }
            }
            None => {
                wake.notified().await;
                continue;
            }
        }
        let snapshot = TRACKER
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
            .and_then(|t| t.take_due(host_id(), Instant::now()));
        let Some(snapshot) = snapshot else { continue };
        let outcome = post(&snapshot).await;
        let mut guard = TRACKER.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(t) = guard.as_mut() {
            let now = Instant::now();
            match outcome {
                PostOutcome::Ok => t.record_result(&snapshot, true, now),
                PostOutcome::NoDevices => {
                    t.record_result(&snapshot, true, now);
                    t.suppress_until(now + crate::mobile_push::NO_DEVICES_SUPPRESS);
                }
                PostOutcome::Failed => t.record_result(&snapshot, false, now),
            }
        }
    }
}

enum PostOutcome {
    Ok,
    NoDevices,
    Failed,
}

#[derive(serde::Deserialize)]
struct Reply {
    #[serde(default)]
    devices: Option<u64>,
}

async fn post(snapshot: &Snapshot) -> PostOutcome {
    if !crate::mobile_push::enabled() {
        return PostOutcome::Ok;
    }
    if crate::mobile_push::devices_suppressed() {
        return PostOutcome::NoDevices;
    }
    let Some((key, base)) = crate::mobile_push::credentials() else {
        // Not signed in: treat as delivered so we do not spin.
        return PostOutcome::Ok;
    };
    let result = crate::provider::shared_http_client()
        .post(format!("{base}/agents/status"))
        .bearer_auth(key)
        .json(snapshot)
        .timeout(SEND_TIMEOUT)
        .send()
        .await;
    match result {
        Ok(resp) if resp.status().is_success() => match resp.json::<Reply>().await {
            Ok(Reply { devices: Some(0) }) => PostOutcome::NoDevices,
            _ => PostOutcome::Ok,
        },
        Ok(resp) => {
            crate::logging::warn(&format!("agents status rejected: HTTP {}", resp.status()));
            PostOutcome::Failed
        }
        Err(error) => {
            crate::logging::warn(&format!("agents status failed: {error}"));
            PostOutcome::Failed
        }
    }
}
