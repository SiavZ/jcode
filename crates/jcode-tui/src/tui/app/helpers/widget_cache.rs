// Purpose: Cache ambient state and per-session todo goals with explicit invalidation and bounded timestamp backdating.
// Invariants: Avoid local probes for SSH clients and refresh synchronously under tests to isolate temporary homes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/helpers_environment.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_tests.rs
// ├── crates/jcode-tui/src/tui/app/observe/events.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// └── crates/jcode-tui/src/tui/app/tui_state_widget.rs
use super::gather_ambient_info_inner;
use crate::todo::TodoItem;
use crate::tui::info_widget::AmbientWidgetData;
use std::sync::Mutex;
use std::time::Duration;

type AmbientInfoCacheEntry = (std::time::Instant, bool, Option<AmbientWidgetData>, bool);

static AMBIENT_INFO_CACHE: Mutex<Option<AmbientInfoCacheEntry>> = Mutex::new(None);

/// Stale-while-revalidate cache for per-session todos plus their goal-level
/// assessments (closed feedback loop etc.). Module-level so the app can force a
/// refresh the moment it persists a todo write locally, instead of showing
/// the previous list until the TTL lapses.
type TodosCacheEntry = (
    std::time::Instant,
    Vec<TodoItem>,
    Vec<crate::todo::TodoGoal>,
    bool,
);
type TodosCache = std::collections::HashMap<String, TodosCacheEntry>;
static TODOS_CACHE: std::sync::LazyLock<Mutex<TodosCache>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Backdate `Instant::now()` by up to `amount`, saturating instead of
/// panicking when the clock's epoch is too recent.
///
/// `Instant` counts from boot on Windows (QPC) and Linux (CLOCK_MONOTONIC), so
/// `Instant::now() - one_hour` panics with "overflow when subtracting duration
/// from instant" when the machine booted more recently than that. This hit
/// real users right after a reboot: the git cache invalidation below runs
/// after every bash/edit tool, crashing the whole TUI (issue #424).
pub(crate) fn backdated_now(amount: Duration) -> std::time::Instant {
    let now = std::time::Instant::now();
    let mut backdate = amount;
    loop {
        if let Some(instant) = now.checked_sub(backdate) {
            return instant;
        }
        if backdate < Duration::from_millis(1) {
            return now;
        }
        backdate /= 2;
    }
}

/// Force the todos widget cache to refetch the given session on its next read.
///
/// Call this right after the app persists a local todo write so the info widget
/// reflects the new list immediately rather than after the 1s TTL.
pub(crate) fn invalidate_todos_cache(session_id: &str) {
    if let Ok(mut cache) = TODOS_CACHE.lock()
        && let Some((ts, _todos, _goals, refreshing)) = cache.get_mut(session_id)
    {
        *ts = backdated_now(Duration::from_secs(3600));
        *refreshing = false;
    }
}

/// Force the ambient widget cache to refetch on its next read.
///
/// Call this after the app changes ambient state (e.g. the `schedule` tool
/// queues or cancels a task) so the ambient panel reflects the new queue/next
/// wake immediately rather than after the 2s TTL.
pub(crate) fn invalidate_ambient_info_cache() {
    if let Ok(mut guard) = AMBIENT_INFO_CACHE.lock()
        && let Some((ts, _enabled, _cached, refreshing)) = guard.as_mut()
    {
        *ts = backdated_now(Duration::from_secs(3600));
        *refreshing = false;
    }
}

/// Test-only: snapshot `(elapsed_secs, refreshing)` for a session's todos cache
/// entry, or `None` when no entry exists yet. Lets tests assert that
/// invalidation backdates the entry so the next gather treats it as expired.
#[cfg(test)]
pub(crate) fn todos_cache_entry_age_for_tests(session_id: &str) -> Option<(u64, bool)> {
    let cache = TODOS_CACHE.lock().ok()?;
    cache
        .get(session_id)
        .map(|(ts, _todos, _goals, refreshing)| (ts.elapsed().as_secs(), *refreshing))
}

/// Test-only: clear the entire todos cache so tests start from a known state.
#[cfg(test)]
pub(crate) fn clear_todos_cache_for_tests() {
    if let Ok(mut cache) = TODOS_CACHE.lock() {
        cache.clear();
    }
}

/// Fetch a session's todos plus its goal-level assessments through the same
/// stale-while-revalidate cache for consumers that need goal metadata
/// (closed feedback loop and objectives) without extra disk reads per frame.
#[cfg(test)]
pub(in crate::tui::app) fn gather_todos_and_goals_for_session(
    session_id: Option<&str>,
) -> (Vec<TodoItem>, Vec<crate::todo::TodoGoal>) {
    if crate::tui::is_ssh_remote() {
        return (Vec::new(), Vec::new());
    }
    use std::time::Instant;

    const TTL: Duration = Duration::from_secs(1);

    let Some(session_id) = session_id else {
        return (Vec::new(), Vec::new());
    };

    fn fetch(session_id: &str) -> (Vec<TodoItem>, Vec<crate::todo::TodoGoal>) {
        (
            crate::todo::load_todos(session_id).unwrap_or_default(),
            crate::todo::load_goals(session_id).unwrap_or_default(),
        )
    }

    if let Ok(mut cache) = TODOS_CACHE.lock() {
        if let Some((ts, todos, goals, refreshing)) = cache.get_mut(session_id) {
            if ts.elapsed() < TTL {
                return (todos.clone(), goals.clone());
            }
            if *refreshing {
                return (todos.clone(), goals.clone());
            }
            let stale = (todos.clone(), goals.clone());
            *refreshing = true;
            let session_id = session_id.to_string();
            std::thread::spawn(move || {
                let (todos, goals) = fetch(&session_id);
                if let Ok(mut cache) = TODOS_CACHE.lock() {
                    cache.insert(session_id, (Instant::now(), todos, goals, false));
                }
            });
            return stale;
        }

        let session_id = session_id.to_string();
        cache.insert(
            session_id.clone(),
            (
                backdated_now(TTL + Duration::from_secs(1)),
                Vec::new(),
                Vec::new(),
                true,
            ),
        );
        std::thread::spawn(move || {
            let (todos, goals) = fetch(&session_id);
            if let Ok(mut cache) = TODOS_CACHE.lock() {
                cache.insert(session_id, (Instant::now(), todos, goals, false));
            }
        });
    }
    (Vec::new(), Vec::new())
}

pub(in crate::tui::app) fn gather_ambient_info(ambient_enabled: bool) -> Option<AmbientWidgetData> {
    if crate::tui::is_ssh_remote() {
        // The cache and queue are laptop-local. The native protocol does not
        // currently carry remote scheduler state, so leave both widget/footer
        // absent instead of displaying unrelated local tasks.
        return None;
    }
    const TTL: Duration = Duration::from_secs(2);

    let refresh = if let Ok(mut guard) = AMBIENT_INFO_CACHE.lock() {
        if let Some((ts, cached_enabled, cached, refreshing)) = guard.as_mut() {
            if *cached_enabled == ambient_enabled && ts.elapsed() < TTL {
                return cached.clone();
            }
            if *cached_enabled == ambient_enabled && *refreshing {
                return cached.clone();
            }
            let stale = if *cached_enabled == ambient_enabled {
                cached.clone()
            } else {
                None
            };
            *refreshing = true;
            *cached_enabled = ambient_enabled;
            // Refresh after the guard is dropped: the synchronous test path
            // re-locks the cache when storing the result, so refreshing while
            // the guard is still alive would self-deadlock.
            Some((stale, false))
        } else {
            *guard = Some((
                backdated_now(TTL + Duration::from_secs(1)),
                ambient_enabled,
                None,
                true,
            ));
            Some((None, true))
        }
    } else {
        None
    };

    let (stale, _first_fill) = refresh?;
    spawn_ambient_info_refresh(ambient_enabled);
    stale
}

/// Refresh the ambient cache off the render path.
///
/// Under `cfg(test)` there is no render loop to serve, and the background
/// refresh is exactly what makes the suite parallel-unsafe: it re-reads the
/// queue under whatever `JCODE_HOME` is current when the thread runs, not when
/// it was queued, so an in-flight refresh can overwrite the cleared process
/// cache with data loaded from another test's temp home (upstream #596). The
/// synchronous tests read via `gather_ambient_info_inner` directly, so keeping
/// the refresh inline under tests is both correct and deterministic.
fn spawn_ambient_info_refresh(ambient_enabled: bool) {
    #[cfg(test)]
    {
        let result = gather_ambient_info_inner(ambient_enabled);
        if let Ok(mut guard) = AMBIENT_INFO_CACHE.lock() {
            *guard = Some((std::time::Instant::now(), ambient_enabled, result, false));
        }
    }
    #[cfg(not(test))]
    {
        std::thread::spawn(move || {
            let result = gather_ambient_info_inner(ambient_enabled);
            if let Ok(mut guard) = AMBIENT_INFO_CACHE.lock() {
                *guard = Some((std::time::Instant::now(), ambient_enabled, result, false));
            }
        });
    }
}

#[cfg(test)]
pub(crate) fn clear_ambient_info_cache_for_tests() {
    if let Ok(mut guard) = AMBIENT_INFO_CACHE.lock() {
        *guard = None;
    }
}
