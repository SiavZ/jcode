// Purpose: Track in-flight profile catalogs and back off consecutive refresh failures.
// Invariants: Only one refresh per profile can run and success clears its failure count.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/catalog_retry.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/catalog_retry.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_catalog_backoff_tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/profile_refresh.rs
use super::*;

#[derive(Debug, Default)]
struct ProfileCatalogRefreshTracker {
    in_flight: HashSet<String>,
    last_attempt_unix: HashMap<String, u64>,
    /// Consecutive failed refresh attempts per profile. Used to back off so a
    /// permanently unreachable profile (no credentials, dead endpoint, local
    /// Ollama that is not running) does not re-attempt every
    /// `MODEL_CATALOG_REFRESH_RETRY_SECS` for the lifetime of the process.
    consecutive_failures: HashMap<String, u32>,
}

static GLOBAL_PROFILE_CATALOG_REFRESH: OnceLock<Mutex<ProfileCatalogRefreshTracker>> =
    OnceLock::new();

fn global_profile_catalog_refresh() -> &'static Mutex<ProfileCatalogRefreshTracker> {
    GLOBAL_PROFILE_CATALOG_REFRESH
        .get_or_init(|| Mutex::new(ProfileCatalogRefreshTracker::default()))
}

/// Clear the process-global profile catalog refresh tracker. Tests that
/// assert a refresh fires must not inherit `last_attempt_unix` backoff (or an
/// in-flight marker) recorded by other tests in the same process.
pub fn reset_profile_catalog_refresh_tracker_for_tests() {
    if let Ok(mut state) = global_profile_catalog_refresh().lock() {
        *state = ProfileCatalogRefreshTracker::default();
    }
}

pub(super) fn begin_profile_catalog_refresh(profile_id: &str) -> bool {
    let Some(now) = current_unix_secs() else {
        return false;
    };
    let Ok(mut state) = global_profile_catalog_refresh().lock() else {
        return false;
    };
    if state.in_flight.contains(profile_id) {
        return false;
    }
    if let Some(last) = state.last_attempt_unix.get(profile_id)
        && now.saturating_sub(*last)
            < profile_catalog_retry_delay_secs(
                state
                    .consecutive_failures
                    .get(profile_id)
                    .copied()
                    .unwrap_or(0),
            )
    {
        return false;
    }
    state.in_flight.insert(profile_id.to_string());
    state.last_attempt_unix.insert(profile_id.to_string(), now);
    true
}

pub(super) fn finish_profile_catalog_refresh(profile_id: &str) {
    if let Ok(mut state) = global_profile_catalog_refresh().lock() {
        state.in_flight.remove(profile_id);
    }
}

/// Exponential backoff for repeatedly failing catalog refreshes: 60s, 2m, 4m,
/// ... capped at one hour. A single success resets the profile to the base
/// retry interval.
pub(super) fn profile_catalog_retry_delay_secs(consecutive_failures: u32) -> u64 {
    const MAX_RETRY_SECS: u64 = 60 * 60;
    MODEL_CATALOG_REFRESH_RETRY_SECS
        .saturating_mul(1u64 << consecutive_failures.min(8))
        .min(MAX_RETRY_SECS)
}

pub(super) fn finish_profile_catalog_refresh_with_outcome(profile_id: &str, succeeded: bool) {
    if let Ok(mut state) = global_profile_catalog_refresh().lock() {
        state.in_flight.remove(profile_id);
        if succeeded {
            state.consecutive_failures.remove(profile_id);
        } else {
            let entry = state
                .consecutive_failures
                .entry(profile_id.to_string())
                .or_insert(0);
            *entry = entry.saturating_add(1);
        }
    }
}
