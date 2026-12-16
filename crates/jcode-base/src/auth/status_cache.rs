//! Purpose: Cache full and fast authentication snapshots and coordinate background refresh and invalidation.
//! Invariants: Snapshots must match the resolved home. At most one stale snapshot refresh runs at a time. Clearing cached snapshots advances the generation.
//! Outbound module/file tree:
//! crates/jcode-base/src/auth/status_cache.rs
//! ├── crates/jcode-base/src/auth/copilot.rs
//! ├── crates/jcode-base/src/auth/credential_signal.rs
//! ├── crates/jcode-base/src/auth/mod.rs
//! ├── crates/jcode-base/src/auth/status_probes.rs
//! ├── crates/jcode-base/src/auth/status_types.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/memory_rerank.rs
//! ├── crates/jcode-base/src/provider/pricing.rs
//! ├── crates/jcode-base/src/storage.rs
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-base/src/auth/status_cache.rs
//! └── crates/jcode-base/src/auth/mod.rs
use super::status_probes::{AuthProbeMode, build_auth_status_uncached};
use super::{AuthState, AuthStatus, env_truthy, running_in_test_harness};
use std::sync::RwLock;
use std::time::Instant;

/// Cached auth status plus the `JCODE_HOME` it was computed under.
///
/// Auth probes read credential files relative to `JCODE_HOME`. Tests swap
/// `JCODE_HOME` to per-test temp dirs, and a status computed under one home
/// must never be served for another (issue #361: parallel provider tests
/// intermittently observed another test's auth snapshot through this global
/// cache). In production the home never changes, so the key check is free.
type CachedAuthStatus = (AuthStatus, Instant, Option<std::ffi::OsString>);

pub(super) static AUTH_STATUS_CACHE: std::sync::LazyLock<RwLock<Option<CachedAuthStatus>>> =
    std::sync::LazyLock::new(|| RwLock::new(None));
pub(super) static AUTH_STATUS_FAST_CACHE: std::sync::LazyLock<RwLock<Option<CachedAuthStatus>>> =
    std::sync::LazyLock::new(|| RwLock::new(None));

pub(super) fn auth_cache_home_key() -> Option<std::ffi::OsString> {
    // The home this thread's probes read, so a test's pinned home counts too.
    let Ok(home) = crate::storage::jcode_dir() else {
        return None;
    };
    Some(home.into_os_string())
}

pub(super) const AUTH_STATUS_CACHE_TTL_SECS: u64 = 30;
const AUTH_STATUS_FAST_CACHE_TTL_SECS: u64 = 60;

/// Bumped whenever the cached auth status is invalidated.
///
/// Lets downstream caches (notably the TUI's prepared-header cache) key on
/// "have credentials changed" without re-running the expensive probes
/// themselves, so a credential change repaints immediately instead of waiting
/// out an unrelated TTL.
static AUTH_STATUS_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Current auth-status generation; see [`AUTH_STATUS_GENERATION`].
pub fn auth_status_generation() -> u64 {
    AUTH_STATUS_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Bump the auth generation without clearing the cached status.
///
/// Tests that only need to observe generation-driven invalidation use this so
/// they do not evict the process-global auth cache that sibling tests in the
/// same binary rely on.
pub fn bump_auth_status_generation_for_tests() {
    AUTH_STATUS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Guards the background refresh spawned by
/// [`AuthStatus::check_fast_nonblocking`] so an expired snapshot triggers one
/// probe thread, not one per frame.
static AUTH_REFRESH_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn auth_timing_logging_enabled() -> bool {
    env_truthy("JCODE_AUTH_TIMING")
}

fn auth_state_label(state: AuthState) -> &'static str {
    match state {
        AuthState::Available => "available",
        AuthState::Expired => "expired",
        AuthState::NotConfigured => "not_configured",
    }
}

fn bool_label(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn log_auth_status_snapshot(event: &str, status: &AuthStatus) {
    crate::logging::auth_event(
        event,
        "all",
        &[
            ("jcode", auth_state_label(status.jcode)),
            ("claude", auth_state_label(status.anthropic.oauth_state)),
            ("openai", auth_state_label(status.openai)),
            ("openrouter", auth_state_label(status.openrouter)),
            ("azure", auth_state_label(status.azure)),
            ("azure_api_auth", bool_label(status.azure_has_api_key)),
            ("azure_entra", bool_label(status.azure_uses_entra)),
            ("bedrock", auth_state_label(status.bedrock)),
            ("copilot", auth_state_label(status.copilot)),
            ("antigravity", auth_state_label(status.antigravity)),
            ("gemini", auth_state_label(status.gemini)),
            ("cursor", auth_state_label(status.cursor)),
            ("google", auth_state_label(status.google)),
        ],
    );
}

impl AuthStatus {
    /// Check all authentication sources and return their status.
    /// Results are cached for 30 seconds to avoid expensive PATH scanning on every frame.
    pub fn check() -> Self {
        let home_key = auth_cache_home_key();
        if let Ok(cache) = AUTH_STATUS_CACHE.read()
            && let Some((ref status, ref when, ref cached_home)) = *cache
            && when.elapsed().as_secs() < AUTH_STATUS_CACHE_TTL_SECS
            && *cached_home == home_key
        {
            return status.clone();
        }

        let status = Self::check_uncached();

        if let Ok(mut cache) = AUTH_STATUS_CACHE.write() {
            *cache = Some((status.clone(), Instant::now(), home_key.clone()));
        }
        if let Ok(mut cache) = AUTH_STATUS_FAST_CACHE.write() {
            *cache = Some((status.clone(), Instant::now(), home_key));
        }

        status
    }

    /// Fast auth snapshot for interactive UI surfaces like `/accounts`.
    ///
    /// Prefers a recent full probe, and otherwise falls back to a cheap
    /// local-files/env-only probe that avoids subprocesses such as
    /// `cursor-agent status` or `sqlite3` lookups. Do not reuse the full cache
    /// forever: external credential files may be deleted or replaced while the
    /// process is running.
    pub fn check_fast() -> Self {
        let home_key = auth_cache_home_key();
        if let Ok(cache) = AUTH_STATUS_CACHE.read()
            && let Some((ref status, ref when, ref cached_home)) = *cache
            && when.elapsed().as_secs() < AUTH_STATUS_CACHE_TTL_SECS
            && *cached_home == home_key
        {
            return status.clone();
        }

        if let Ok(cache) = AUTH_STATUS_FAST_CACHE.read()
            && let Some((ref status, ref when, ref cached_home)) = *cache
            && when.elapsed().as_secs() < AUTH_STATUS_FAST_CACHE_TTL_SECS
            && *cached_home == home_key
        {
            return status.clone();
        }

        // Single-flight: a startup prewarm (see `prewarm_fast_in_background`)
        // may already be probing. Wait for it and reuse its snapshot instead of
        // running a second identical probe in parallel on the frame thread.
        static PROBE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _probe_guard = PROBE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Ok(cache) = AUTH_STATUS_FAST_CACHE.read()
            && let Some((ref status, ref when, ref cached_home)) = *cache
            && when.elapsed().as_secs() < AUTH_STATUS_FAST_CACHE_TTL_SECS
            && *cached_home == home_key
        {
            return status.clone();
        }

        let status = Self::check_uncached_fast();
        if let Ok(mut cache) = AUTH_STATUS_FAST_CACHE.write() {
            *cache = Some((status.clone(), Instant::now(), home_key));
        }

        status
    }

    /// Start the fast auth probe on a background thread so the first TUI
    /// frame finds a warm snapshot instead of paying ~5-10ms of credential
    /// file reads inline. Safe to call any time: [`Self::check_fast`] is
    /// single-flight, so a caller that races the prewarm waits for it rather
    /// than probing twice.
    pub fn prewarm_fast_in_background() {
        if running_in_test_harness() {
            return;
        }
        if let Err(error) = std::thread::Builder::new()
            .name("auth-prewarm".into())
            .spawn(|| {
                Self::check_fast();
            })
        {
            crate::logging::debug(&format!("Could not start auth prewarm: {error}"));
        }
    }

    /// Non-blocking auth snapshot for per-frame render paths (the TUI header).
    ///
    /// [`Self::check_fast`] blocks on a cold probe (~20-30ms of credential-file
    /// reads on this hardware), and the TUI's prepared-header cache re-probes
    /// every TTL lapse - directly on the render thread, where it showed up as a
    /// periodic 40-55ms frame while typing. This variant never runs a probe on
    /// the caller's thread once a snapshot exists: it serves the freshest
    /// cached snapshot (even if expired) and refreshes the cache on a detached
    /// background thread, bumping the auth generation when the refreshed
    /// snapshot actually differs so signature-keyed caches repaint.
    ///
    /// The only blocking case is the very first call in a process with no
    /// cached snapshot at all, which matches the old behavior for frame one.
    /// Tests always take the blocking path: background refreshes racing
    /// per-test `JCODE_HOME` swaps would poison the shared cache.
    pub fn check_fast_nonblocking() -> Self {
        if running_in_test_harness() {
            return Self::check_fast();
        }

        let home_key = auth_cache_home_key();
        if let Ok(cache) = AUTH_STATUS_CACHE.read()
            && let Some((ref status, ref when, ref cached_home)) = *cache
            && when.elapsed().as_secs() < AUTH_STATUS_CACHE_TTL_SECS
            && *cached_home == home_key
        {
            return status.clone();
        }

        let stale = match AUTH_STATUS_FAST_CACHE.read() {
            Ok(cache) => cache.clone(),
            Err(_) => None,
        }
        .filter(|(_, _, cached_home)| *cached_home == home_key);

        let Some((status, when, _)) = stale else {
            // First probe of the process: nothing to serve yet.
            return Self::check_fast();
        };

        if when.elapsed().as_secs() >= AUTH_STATUS_FAST_CACHE_TTL_SECS
            && !AUTH_REFRESH_IN_FLIGHT.swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            let previous = status.clone();
            std::thread::Builder::new()
                .name("auth-refresh".into())
                .spawn(move || {
                    let refreshed = Self::check_uncached_fast();
                    let changed = format!("{previous:?}") != format!("{refreshed:?}");
                    if let Ok(mut cache) = AUTH_STATUS_FAST_CACHE.write() {
                        *cache = Some((refreshed, Instant::now(), auth_cache_home_key()));
                    }
                    AUTH_REFRESH_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
                    if changed {
                        AUTH_STATUS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                })
                .map(drop)
                .unwrap_or_else(|_| {
                    AUTH_REFRESH_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release)
                });
        }

        status
    }

    /// Clear only the cached auth snapshots.
    ///
    /// In-memory credential selection can change without waking provider
    /// retry loops. Advance the status generation but skip the wider
    /// invalidations performed by [`Self::invalidate_cache`].
    pub fn invalidate_cached_status() {
        if let Ok(mut cache) = AUTH_STATUS_CACHE.write() {
            *cache = None;
        }
        if let Ok(mut cache) = AUTH_STATUS_FAST_CACHE.write() {
            *cache = None;
        }
        AUTH_STATUS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Invalidate all auth-derived state after credentials actually change.
    pub fn invalidate_cache() {
        Self::invalidate_cached_status();
        // Wake provider retry loops sleeping on the previous account's limit.
        crate::auth::credential_signal::bump();
        crate::auth::copilot::invalidate_github_token_cache();
        crate::provider::pricing::invalidate_auth_pricing_memos();
        crate::memory_rerank::clear_failure_backoff();
        crate::logging::auth_event("auth_status_cache_invalidated", "all", &[]);
    }

    fn check_uncached() -> Self {
        let (status, _) = build_auth_status_uncached(AuthProbeMode::Full);
        log_auth_status_snapshot("auth_status_check", &status);
        status
    }

    fn check_uncached_fast() -> Self {
        let total_start = Instant::now();
        let (status, timings) = build_auth_status_uncached(AuthProbeMode::Fast);

        let nonzero: Vec<String> = timings
            .iter()
            .filter(|(_, ms)| *ms > 0)
            .map(|(name, ms)| format!("{name}={ms}ms"))
            .collect();
        if auth_timing_logging_enabled() {
            crate::logging::info(&format!(
                "[TIMING] auth_check_fast: total={}ms, nonzero=[{}]",
                total_start.elapsed().as_millis(),
                nonzero.join(", ")
            ));
        }

        log_auth_status_snapshot("auth_status_check_fast", &status);
        status
    }
}
