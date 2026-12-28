// Purpose: Detect file and environment changes, publish reload generations and reseed provider context limits.
// Invariants: Keep old references valid, fingerprint after loading and release the cache write lock before account synchronization or callbacks.
// Outbound module/file tree:
// crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/cache_invalidation.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/config_file.rs
// ├── crates/jcode-base/src/config/environment.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: fn() reload callbacks [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/swarm/inline.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_watchdog.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-app-core/src/tool/communicate/dispatch.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/assignment.rs
// ├── crates/jcode-app-core/src/tool/websearch.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config_color_tests.rs
// ├── crates/jcode-base/src/config_tests/default_provider.rs
// ├── crates/jcode-base/src/config_tests/persistence.rs
// ├── crates/jcode-base/src/config_tests/reload.rs
// ├── crates/jcode-base/src/external_auth/rerun_safety_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_keybindings.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_inline_swarm.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_inline_swarm_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-tui/src/tui/app/window_account/failover.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/session_picker/time_labels.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/resume_canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/scrolling.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/idle_animation_partial/animation_cadence.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/input_layout.rs
// └── crates/jcode-tui/src/tui/ui_tests/pinned_todo_regressions.rs
use super::{Config, environment::config_env_fingerprint};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, Instant, SystemTime};

const CONFIG_CACHE_CHECK_INTERVAL: Duration = if cfg!(test) {
    Duration::ZERO
} else {
    Duration::from_millis(500)
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigCacheFingerprint {
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
    len: Option<u64>,
    global_path: Option<PathBuf>,
    global_modified: Option<SystemTime>,
    global_len: Option<u64>,
    env: Vec<(String, String)>,
}

impl ConfigCacheFingerprint {
    fn current() -> Self {
        let path = Config::path();
        let metadata = path.as_ref().and_then(|path| std::fs::metadata(path).ok());
        let global_path = Config::global_path();
        let global_metadata = global_path
            .as_ref()
            .and_then(|path| std::fs::metadata(path).ok());
        Self {
            path,
            modified: metadata
                .as_ref()
                .and_then(|metadata| metadata.modified().ok()),
            len: metadata.as_ref().map(std::fs::Metadata::len),
            global_path,
            global_modified: global_metadata
                .as_ref()
                .and_then(|metadata| metadata.modified().ok()),
            global_len: global_metadata.as_ref().map(std::fs::Metadata::len),
            env: config_env_fingerprint(),
        }
    }
}

struct ConfigCache {
    config: &'static Config,
    fingerprint: ConfigCacheFingerprint,
    last_checked: Option<Instant>,
    force_reload: bool,
}

static CONFIG_CACHE: LazyLock<RwLock<ConfigCache>> = LazyLock::new(|| {
    let config = leak_config(Config::load());
    // Fingerprint after the load: applying env overrides may set env vars
    // (e.g. copilot_premium -> JCODE_COPILOT_PREMIUM), and fingerprinting
    // first would guarantee a spurious full reload on the next check.
    let fingerprint = ConfigCacheFingerprint::current();
    // Seed the global context-limit cache from named provider configs on first
    // load so every codepath (TUI info widget, compaction budget, model
    // switching) sees user-configured `context_window` values from the start.
    // Read from the loaded config directly to avoid recursing into config(),
    // which would deadlock on the still-initializing CONFIG_CACHE.
    populate_context_limits_from_config_ref(config);
    RwLock::new(ConfigCache {
        config,
        fingerprint,
        last_checked: Some(Instant::now()),
        force_reload: false,
    })
});

fn leak_config(config: Config) -> &'static Config {
    Box::leak(Box::new(config))
}

/// Seed the global context-limit cache from a config reference directly.
///
/// Used during CONFIG_CACHE initialization (where calling config() would
/// deadlock) and shares its logic with
/// `crate::provider::populate_context_limits_from_config`.
pub(super) fn populate_context_limits_from_config_ref(cfg: &Config) {
    crate::provider::populate_context_limits_from_config_value(cfg);
}

/// Get the global config instance.
///
/// The returned reference is backed by a reloadable process cache. Calls check
/// the config file path/metadata and relevant environment overrides on a short
/// throttle, not every frame. When those inputs change, the next checked call
/// reloads config.toml and invalidates dependent auth/model caches. Older
/// references remain valid for the duration of any in-flight operation.
pub fn config() -> &'static Config {
    let now = Instant::now();
    // A snapshot of another home is never served within the throttle: tests pin
    // per-thread homes, so one thread's reload must not answer another's call.
    // Only a pinned thread or a test can switch homes, so the hot production
    // path skips resolving the home.
    let path = (crate::storage::jcode_dir_is_pinned() || crate::storage::is_test_process())
        .then(Config::path);
    let same_home = |cache: &ConfigCache| {
        path.as_ref()
            .is_none_or(|path| cache.fingerprint.path == *path)
    };
    let just_checked = |cache: &ConfigCache, now: Instant| {
        cache
            .last_checked
            .is_some_and(|at| now.duration_since(at) < CONFIG_CACHE_CHECK_INTERVAL)
    };
    if let Ok(cache) = CONFIG_CACHE.read()
        && !cache.force_reload
        && just_checked(&cache, now)
        && same_home(&cache)
    {
        return cache.config;
    }

    let mut reload_reason = None;
    let mut changed_default_route = None;
    let config = {
        let mut cache = CONFIG_CACHE
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let now = Instant::now();
        if !cache.force_reload && just_checked(&cache, now) && same_home(&cache) {
            return cache.config;
        }

        let fingerprint = ConfigCacheFingerprint::current();
        cache.last_checked = Some(now);
        if cache.force_reload || cache.fingerprint != fingerprint {
            reload_reason = Some(describe_config_reload(
                cache.force_reload,
                &cache.fingerprint,
                &fingerprint,
            ));
            let next = Config::load();
            // Direct file edits bypass set_default_model's account-pool sync.
            // Reconcile only a changed default in the same home, so unrelated
            // reloads never undo a deliberate pool ordering change.
            if cache.fingerprint.path == fingerprint.path
                && cache.config.provider.default_provider != next.provider.default_provider
            {
                changed_default_route = next.provider.default_provider.clone();
            }
            cache.config = leak_config(next);
            // Loading applies env overrides that can themselves set env vars
            // (e.g. copilot_premium propagates config -> JCODE_COPILOT_PREMIUM).
            // Re-fingerprint after the load so those self-inflicted env changes
            // don't trigger a guaranteed second reload on the next check.
            cache.fingerprint = ConfigCacheFingerprint::current();
            cache.force_reload = false;
        }
        cache.config
    };

    // Auth lookups may consult config, so do this after releasing CONFIG_CACHE.
    if let Some(route) = changed_default_route
        && let Err(error) = crate::auth::account_pool::sync_order_with_default_route(&route)
    {
        crate::logging::error(&format!(
            "Could not sync account order after config edit: {error}"
        ));
    }

    if let Some(reason) = reload_reason {
        crate::logging::info(&format!("CONFIG_RELOAD {}", reason));
        // A config reload can change config-derived system prompt sections
        // (feature toggles, ...), which legitimately invalidates the
        // KV cache prefix of warm sessions. Document it so a subsequent
        // harness-attributed cache miss is surfaced with this cause instead of
        // as an unexplained prompt mutation.
        crate::cache_invalidation::record("config reload", &reason);
        notify_config_reloaded();
        // Re-seed the global context-limit cache so user edits to named
        // provider `context_window` values take effect without a restart.
        // Seed from this snapshot: calling `config()` again could reload anew.
        populate_context_limits_from_config_ref(config);
    }

    config
}

fn describe_config_reload(
    forced: bool,
    previous: &ConfigCacheFingerprint,
    next: &ConfigCacheFingerprint,
) -> String {
    let mut parts = Vec::new();
    if forced {
        parts.push("forced=true".to_string());
    }
    if previous.path != next.path {
        parts.push(format!(
            "path={:?}->{:?}",
            previous.path.as_ref().map(|p| p.display().to_string()),
            next.path.as_ref().map(|p| p.display().to_string())
        ));
    }
    if previous.modified != next.modified {
        parts.push("modified_changed=true".to_string());
    }
    if previous.len != next.len {
        parts.push(format!("len={:?}->{:?}", previous.len, next.len));
    }
    if previous.global_path != next.global_path {
        parts.push(format!(
            "global_path={:?}->{:?}",
            previous
                .global_path
                .as_ref()
                .map(|p| p.display().to_string()),
            next.global_path.as_ref().map(|p| p.display().to_string())
        ));
    }
    if previous.global_modified != next.global_modified {
        parts.push("global_modified_changed=true".to_string());
    }
    if previous.global_len != next.global_len {
        parts.push(format!(
            "global_len={:?}->{:?}",
            previous.global_len, next.global_len
        ));
    }
    let env_changes = describe_env_changes(&previous.env, &next.env);
    if !env_changes.is_empty() {
        parts.push(format!("env=[{}]", env_changes.join(", ")));
    }
    if parts.is_empty() {
        "unchanged".to_string()
    } else {
        parts.join(" ")
    }
}

fn describe_env_changes(previous: &[(String, String)], next: &[(String, String)]) -> Vec<String> {
    let previous_map: BTreeMap<&str, &str> = previous
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let next_map: BTreeMap<&str, &str> = next
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let keys: BTreeSet<&str> = previous_map
        .keys()
        .chain(next_map.keys())
        .copied()
        .collect();

    keys.into_iter()
        .filter_map(|key| match (previous_map.get(key), next_map.get(key)) {
            (Some(previous), Some(next)) if previous != next => Some(format!(
                "{}:changed({}->{})",
                key,
                env_value_fingerprint(previous),
                env_value_fingerprint(next)
            )),
            (None, Some(next)) => Some(format!("{}:added({})", key, env_value_fingerprint(next))),
            (Some(previous), None) => Some(format!(
                "{}:removed({})",
                key,
                env_value_fingerprint(previous)
            )),
            _ => None,
        })
        .collect()
}

fn env_value_fingerprint(value: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    format!("len:{} hash:{:016x}", value.len(), hasher.finish())
}

pub fn invalidate_config_cache() {
    let mut cache = CONFIG_CACHE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.force_reload = true;
    drop(cache);
    notify_config_reloaded();
}

/// Let the next [`config`] call look at the file, also within the throttle. Unlike
/// [`invalidate_config_cache`] this reloads nothing if the file did not change.
pub fn recheck_config_cache() {
    CONFIG_CACHE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .last_checked = None;
}

fn notify_config_reloaded() {
    CONFIG_RELOAD_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    for listener in CONFIG_RELOAD_LISTENERS
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
    {
        listener();
    }
}

/// Monotonic counter bumped every time the config cache reloads.
///
/// Callers that snapshot config-derived state (e.g. the TUI's parsed
/// keybindings) can poll this cheaply and re-derive their snapshot when the
/// generation changes, giving instant hot-reload of config edits without a
/// restart.
static CONFIG_RELOAD_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Current config reload generation. Increments after every cache reload.
pub fn config_reload_generation() -> u64 {
    CONFIG_RELOAD_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Listeners invoked after the config cache reloads.
///
/// Config is a foundational module, so instead of reaching up into higher-level
/// subsystems (auth cache, event bus) on reload, those subsystems register a
/// reaction here at startup. This keeps config free of upward dependencies and
/// breaks the config -> auth / config -> bus cycle edges.
/// Type of a config reload listener callback.
type ConfigReloadListener = fn();

static CONFIG_RELOAD_LISTENERS: LazyLock<RwLock<Vec<ConfigReloadListener>>> =
    LazyLock::new(|| RwLock::new(Vec::new()));

/// Register a callback to run after the config cache reloads.
///
/// Callbacks must be cheap and non-blocking; they run on whichever thread
/// triggers the reload. Intended to be called once per subsystem during
/// process startup.
pub fn on_config_reloaded(listener: fn()) {
    CONFIG_RELOAD_LISTENERS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(listener);
}
