// Purpose: Expose the generation shared by credential invalidation and nonblocking snapshot refresh.
// Invariants: Generation reads never probe credentials and test increments leave both cached snapshots intact.
// Outbound module/file tree:
// crates/jcode-base/src/auth/status_cache/generation.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/status_cache/generation.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// └── crates/jcode-base/src/auth/status_cache/invalidation.rs
/// Bumped whenever the cached auth status is invalidated.
///
/// Lets downstream caches (notably the TUI's prepared-header cache) key on
/// "have credentials changed" without re-running the expensive probes
/// themselves, so a credential change repaints immediately instead of waiting
/// out an unrelated TTL.
pub(super) static AUTH_STATUS_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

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
