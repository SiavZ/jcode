// Purpose: Store process-local changes and merge them with inherited OS variables for reads and snapshots.
// Invariants: Writes leave the process environment intact. Removed keys mask inherited values and Windows keys compare case-insensitively.
// Outbound module/file tree:
// crates/jcode-env/src/overlay.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-env/src/overlay.rs
// ├── crates/jcode-app-core/src/server/available_models_cache_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/overload.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/resume_bookkeeping.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/comm_plan_tests.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-app-core/src/server/swarm_hooks.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/status.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_status_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
// ├── crates/jcode-app-core/src/tool/browser_jev.rs
// ├── crates/jcode-app-core/src/tool/browser_session_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/provider.rs
// ├── crates/jcode-app-core/src/tool/browser_user_browser_tests.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev/host.rs
// ├── crates/jcode-env/src/directories.rs
// ├── crates/jcode-env/src/guard.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/process.rs
// ├── crates/jcode-env/src/tests.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial.rs
// └── crates/jcode-tui/src/tui/ui_tests/pinned_todo_regressions.rs
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::sync::{OnceLock, RwLock};

/// `Some(value)` = set, `None` = removed.
type Overlay = BTreeMap<OsString, (OsString, Option<OsString>)>;

fn overlay() -> &'static RwLock<Overlay> {
    static OVERLAY: OnceLock<RwLock<Overlay>> = OnceLock::new();
    OVERLAY.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn read() -> std::sync::RwLockReadGuard<'static, Overlay> {
    overlay().read().unwrap_or_else(|e| e.into_inner())
}

fn write() -> std::sync::RwLockWriteGuard<'static, Overlay> {
    overlay().write().unwrap_or_else(|e| e.into_inner())
}

/// Lookup key. Windows env names are case-insensitive.
fn norm(key: &OsStr) -> OsString {
    if cfg!(windows) {
        key.to_string_lossy().to_uppercase().into()
    } else {
        key.to_os_string()
    }
}

/// Set a variable in the jcode environment overlay. Does not touch the real
/// process environment.
pub fn set_var<K: AsRef<OsStr>, V: AsRef<OsStr>>(key: K, value: V) {
    let key = key.as_ref();
    write().insert(
        norm(key),
        (key.to_os_string(), Some(value.as_ref().to_os_string())),
    );
}

/// Remove a variable from the jcode environment view (masks the real env).
pub fn remove_var<K: AsRef<OsStr>>(key: K) {
    let key = key.as_ref();
    write().insert(norm(key), (key.to_os_string(), None));
}

/// Overlay-aware `std::env::var_os`.
pub fn var_os<K: AsRef<OsStr>>(key: K) -> Option<OsString> {
    let key = key.as_ref();
    if let Some((_, value)) = read().get(&norm(key)) {
        return value.clone();
    }
    std::env::var_os(key)
}

/// Overlay-aware `std::env::vars_os`.
pub fn vars_os() -> std::vec::IntoIter<(OsString, OsString)> {
    let overlay = read();
    let mut out: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| !overlay.contains_key(&norm(k)))
        .collect();
    out.extend(
        overlay
            .values()
            .filter_map(|(k, v)| v.as_ref().map(|v| (k.clone(), v.clone()))),
    );
    out.into_iter()
}

/// Snapshot of overlay entries: `(key, Some(value))` for set, `None` for removed.
pub fn overlay_entries() -> Vec<(OsString, Option<OsString>)> {
    read().values().cloned().collect()
}

pub(super) fn overlay_path(key: &str) -> Option<Option<std::path::PathBuf>> {
    read()
        .get(&norm(OsStr::new(key)))
        .map(|(_, v)| v.clone().filter(|v| !v.is_empty()).map(Into::into))
}
