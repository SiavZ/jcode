// Purpose: Cache full and fast authentication snapshots and refresh stale status off the UI thread.
// Invariants: Snapshots must match the resolved home. At most one stale snapshot refresh runs at a time. Tests always probe synchronously.
// Outbound module/file tree:
// crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_cache/generation.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/status_cache_tests.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/account_login.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/provider_keys_1_tests.rs
// ├── crates/jcode-base/src/auth/status_cache_tests.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/auth/tests/commands_and_cache.rs
// ├── crates/jcode-base/src/auth/tests/login_sources.rs
// ├── crates/jcode-base/src/auth/tests/provider_status.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth/rerun_safety_tests.rs
// ├── crates/jcode-base/tests/header_cost_probe.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// └── crates/jcode-tui/src/tui/ui_prepare/header_cache.rs
use super::status_probes::{AuthProbeMode, build_auth_status_uncached};
use super::{AuthState, AuthStatus, env_truthy, running_in_test_harness};
use std::time::Instant;

pub(super) mod generation;
pub(super) mod invalidation;
use generation::AUTH_STATUS_GENERATION;
use invalidation::{AUTH_STATUS_CACHE, AUTH_STATUS_FAST_CACHE};

pub(super) fn auth_cache_home_key() -> Option<std::ffi::OsString> {
    // The home this thread's probes read, so a test's pinned home counts too.
    let Ok(home) = crate::storage::jcode_dir() else {
        return None;
    };
    Some(home.into_os_string())
}

pub(super) const AUTH_STATUS_CACHE_TTL_SECS: u64 = 30;
const AUTH_STATUS_FAST_CACHE_TTL_SECS: u64 = 60;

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
    /// Presence may use a recent result, but must never start or wait for an
    /// auth probe. Both full and fast probes populate the fast cache.
    pub(crate) fn try_cached() -> Option<Self> {
        let home = auth_cache_home_key();
        let Ok(cache) = AUTH_STATUS_FAST_CACHE.try_read() else {
            return None;
        };
        let (status, when, cached_home) = cache.as_ref()?;
        (*cached_home == home && when.elapsed().as_secs() < AUTH_STATUS_FAST_CACHE_TTL_SECS)
            .then(|| status.clone())
    }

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

#[cfg(test)]
#[path = "status_cache_tests.rs"]
mod tests;
