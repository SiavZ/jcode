// Purpose: Own both snapshot caches and notify dependent services when credentials change.
// Invariants: Clearing cached snapshots advances the generation. Only full invalidation wakes retry loops and clears dependent provider caches.
// Outbound module/file tree:
// crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/credential_signal.rs
// ├── crates/jcode-base/src/auth/status_cache/generation.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory_rerank.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/auth/account_control.rs
// ├── crates/jcode-base/src/auth/api_key_login.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot_login.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/external/trust.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/muse/store.rs
// ├── crates/jcode-base/src/auth/provider_keys_1_tests.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/auth/status_cache_tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/auth/tests/commands_and_cache.rs
// ├── crates/jcode-base/src/auth/tests/login_sources.rs
// ├── crates/jcode-base/src/auth/tests/provider_status.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/local.rs
// └── crates/jcode-base/src/usage/credential_cache_tests.rs
use super::super::AuthStatus;
use super::generation::AUTH_STATUS_GENERATION;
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

pub(in crate::auth) static AUTH_STATUS_CACHE: std::sync::LazyLock<
    RwLock<Option<CachedAuthStatus>>,
> = std::sync::LazyLock::new(|| RwLock::new(None));
pub(in crate::auth) static AUTH_STATUS_FAST_CACHE: std::sync::LazyLock<
    RwLock<Option<CachedAuthStatus>>,
> = std::sync::LazyLock::new(|| RwLock::new(None));

impl AuthStatus {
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
}
