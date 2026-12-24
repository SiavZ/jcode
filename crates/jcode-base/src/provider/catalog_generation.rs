// Purpose: Hold the process-wide provider catalog generation that invalidates memoized route catalogs.
// Invariants: The counter only increases. Every bump invalidates all memo entries recorded under an earlier generation.
// Outbound module/file tree:
// crates/jcode-base/src/provider/catalog_generation.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/catalog_generation.rs
// ├── crates/jcode-base/src/bus/models_updated.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// └── crates/jcode-base/src/provider/mod.rs
//! Process-wide provider catalog generation counter.
//!
//! A leaf module so the event bus can invalidate route memos without
//! depending on the catalog scheduler and the provider graph behind it.

/// Bumped whenever provider catalogs change out-of-band (prefetch completion,
/// forced catalog refresh, auth changes). Invalidates every shared memo entry.
static CATALOG_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(super) fn catalog_generation() -> u64 {
    CATALOG_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Invalidate every memoized route catalog in the process. Called when
/// catalogs change out-of-band (refresh completion, auth changes), which is
/// what keeps the route memo TTL a backstop rather than the mechanism.
pub fn bump_catalog_generation() {
    CATALOG_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}
