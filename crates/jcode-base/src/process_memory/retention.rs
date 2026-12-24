// Purpose: Purge idle allocator pages and debounce threshold-driven trims.
// Invariants: Use the post-release retention floor for subsequent growth checks and honor the disabled threshold.
// Outbound module/file tree:
// crates/jcode-base/src/process_memory/retention.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/process_memory/allocator.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: Linux procfs [runtime]
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tikv_jemalloc_ctl [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/process_memory/retention.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/process_memory/tests.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
use super::*;
use anyhow::Result;

pub fn purge_allocator() -> Result<AllocatorTuningInfo> {
    #[cfg(feature = "jemalloc")]
    {
        logging::info("purging jemalloc allocator arenas");
        let _ = jemalloc_void_ctl("thread.idle");
        let arena_count = tikv_jemalloc_ctl::arenas::narenas::read()
            .map_err(|e| anyhow::anyhow!("failed to read jemalloc arena count: {}", e))?;
        let mut initialized_arenas = 0u64;
        for arena_idx in 0..arena_count {
            if jemalloc_read_dynamic::<bool>(&format!("arena.{arena_idx}.initialized"))
                .unwrap_or(false)
            {
                initialized_arenas += 1;
                jemalloc_void_ctl(&format!("arena.{arena_idx}.purge"))?;
            }
        }

        Ok(jemalloc_tuning_info().unwrap_or(AllocatorTuningInfo {
            available: true,
            initialized_arenas: Some(initialized_arenas),
            ..AllocatorTuningInfo::default()
        }))
    }

    #[cfg(all(target_os = "linux", target_env = "gnu", not(feature = "jemalloc")))]
    {
        // glibc has no arena purge API, but malloc_trim(0) walks all arenas
        // and returns freed pages to the OS (MADV_DONTNEED), which is the
        // equivalent retained-memory release.
        logging::info("purging glibc allocator via malloc_trim(0)");
        release_retained_heap("debug_allocator_purge");
        Ok(AllocatorTuningInfo {
            available: true,
            ..AllocatorTuningInfo::default()
        })
    }

    #[cfg(all(
        not(all(target_os = "linux", target_env = "gnu")),
        not(feature = "jemalloc")
    ))]
    {
        logging::warn("allocator purge requested but no purge mechanism is available");
        Err(anyhow::anyhow!(
            "allocator purge unavailable on this platform: rebuild with --features jemalloc"
        ))
    }
}

/// Return freed-but-retained heap pages to the OS.
///
/// glibc malloc keeps pages freed by large transient allocations (history
/// loads, provider payloads, render caches) inside its arenas, which shows up
/// as unattributed RSS that never shrinks. On jemalloc builds this purges all
/// arenas; on Linux system-allocator builds it calls `malloc_trim(0)`; on
/// other platforms it is a no-op.
pub fn release_retained_heap(reason: &str) {
    #[cfg(feature = "jemalloc")]
    {
        if let Err(err) = purge_allocator() {
            logging::info(&format!("jemalloc purge ({reason}) failed: {err}"));
        } else {
            logging::debug(&format!("jemalloc purge ({reason}) completed"));
        }
    }

    #[cfg(all(target_os = "linux", target_env = "gnu", not(feature = "jemalloc")))]
    {
        let trimmed = jcode_sys::malloc_trim();
        logging::debug(&format!(
            "malloc_trim ({reason}): {}",
            if trimmed {
                "released pages"
            } else {
                "no pages to release"
            }
        ));
    }

    #[cfg(all(
        not(all(target_os = "linux", target_env = "gnu")),
        not(feature = "jemalloc")
    ))]
    {
        let _ = reason;
    }

    // Whatever apparent retention remains after the release is the
    // unrecoverable floor (fragmentation residual); measure future growth
    // from it so retention-triggered callers stay quiet at steady state.
    record_post_trim_retention_baseline();
}

static LAST_HEAP_RELEASE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Debounced [`release_retained_heap`]: skips the release when one already ran
/// within `min_interval`. Returns true when a release was performed.
pub fn release_retained_heap_debounced(reason: &str, min_interval: std::time::Duration) -> bool {
    use std::sync::atomic::Ordering;

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    let last_ms = LAST_HEAP_RELEASE_MS.load(Ordering::Relaxed);
    if now_ms.saturating_sub(last_ms) < min_interval.as_millis() as u64 {
        return false;
    }
    if LAST_HEAP_RELEASE_MS
        .compare_exchange(last_ms, now_ms, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return false;
    }
    release_retained_heap(reason);
    true
}

/// Default apparent-retention growth threshold that triggers a background trim.
pub const DEFAULT_RETENTION_TRIM_THRESHOLD_BYTES: u64 = 64 * 1024 * 1024;

/// Post-trim apparent-retention baseline (bytes). Updated after every
/// [`release_retained_heap`] and ratcheted down when current apparent
/// retention falls below it, so growth is always measured from the floor.
static POST_TRIM_APPARENT_RETENTION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Resident anonymous memory not accounted for by live allocator bytes:
/// freed-but-still-resident heap pages plus fragmentation overhead. This is
/// the memory a trim/purge can plausibly return to the OS, measured from the
/// OS side (RssAnon) minus the allocator's live bytes.
///
/// Allocator-reported "retained/free" counters are the wrong trigger metric
/// on glibc: `malloc_trim` releases the physical pages behind free chunks
/// (MADV_DONTNEED) but the chunks remain in `fordblks`, so that counter never
/// drops after a trim and a threshold on it re-fires forever.
#[cfg(target_os = "linux")]
fn apparent_heap_retention_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let rss_anon = parse_proc_status_value_bytes(&status, "RssAnon:")?;
    let live = allocator_info().stats.as_ref()?.allocated_bytes?;
    Some(rss_anon.saturating_sub(live))
}

#[cfg(not(target_os = "linux"))]
fn apparent_heap_retention_bytes() -> Option<u64> {
    None
}

/// Refresh the post-trim baseline from the current apparent retention.
fn record_post_trim_retention_baseline() {
    if let Some(apparent) = apparent_heap_retention_bytes() {
        POST_TRIM_APPARENT_RETENTION.store(apparent, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Pure trigger decision for retention-based trimming: has apparent retention
/// grown at least `threshold` bytes above the post-trim `baseline`?
pub(super) fn retention_growth_exceeds(apparent: u64, baseline: u64, threshold: u64) -> bool {
    apparent.saturating_sub(baseline) >= threshold
}

/// Release retained heap when apparent retention (RssAnon minus live
/// allocator bytes) has grown at least `threshold_bytes` above the post-trim
/// baseline. Intended for periodic (heartbeat) callers: cheap when below
/// threshold (one /proc/self/status read + allocator stats read), debounced
/// against other release paths when above it. Returns true when a release ran.
///
/// This closes the gap left by event-driven trims (turn completion, history
/// load): a server hosting many mostly-idle sessions can accumulate hundreds
/// of MB of freed-but-resident pages without ever hitting those event hooks.
/// Measuring *growth above the post-trim floor* keeps the watchdog quiet at
/// steady state: the unrecoverable fragmentation residual left after a trim
/// becomes the new baseline instead of re-triggering every cycle.
pub fn release_retained_heap_if_excessive(
    reason: &str,
    threshold_bytes: u64,
    min_interval: std::time::Duration,
) -> bool {
    use std::sync::atomic::Ordering;

    let Some(apparent) = apparent_heap_retention_bytes() else {
        // No OS-side metric available (non-Linux, or allocator stats missing):
        // fall back to the allocator-reported retained counter as an absolute
        // threshold. Coarse, but better than never trimming.
        let retained = allocator_info()
            .stats
            .and_then(|stats| stats.retained_bytes)
            .unwrap_or(0);
        if retained < threshold_bytes {
            return false;
        }
        return release_retained_heap_debounced(reason, min_interval);
    };

    // Ratchet the baseline down so growth is measured from the true floor
    // (e.g. after freed pages get reused into live memory).
    let mut baseline = POST_TRIM_APPARENT_RETENTION.load(Ordering::Relaxed);
    if apparent < baseline {
        POST_TRIM_APPARENT_RETENTION.store(apparent, Ordering::Relaxed);
        baseline = apparent;
    }

    if !retention_growth_exceeds(apparent, baseline, threshold_bytes) {
        return false;
    }

    let released = release_retained_heap_debounced(reason, min_interval);
    if released {
        let after = apparent_heap_retention_bytes().unwrap_or(apparent);
        logging::info(&format!(
            "retained-heap trim ({reason}): apparent retention {} MB grew {} MB above post-trim baseline {} MB (threshold {} MB); recovered ~{} MB",
            apparent / (1024 * 1024),
            (apparent - baseline) / (1024 * 1024),
            baseline / (1024 * 1024),
            threshold_bytes / (1024 * 1024),
            apparent.saturating_sub(after) / (1024 * 1024),
        ));
    }
    released
}

/// Retention trim threshold in bytes, from `JCODE_HEAP_RETENTION_TRIM_MB`
/// (in MiB), falling back to [`DEFAULT_RETENTION_TRIM_THRESHOLD_BYTES`].
/// `0` disables retention-triggered trimming (returns `u64::MAX`).
pub fn retention_trim_threshold_bytes() -> u64 {
    parse_retention_trim_threshold(
        jcode_env::var("JCODE_HEAP_RETENTION_TRIM_MB")
            .ok()
            .as_deref(),
    )
}

pub(super) fn parse_retention_trim_threshold(value: Option<&str>) -> u64 {
    match value.and_then(|value| value.trim().parse::<u64>().ok()) {
        Some(0) => u64::MAX,
        Some(mb) => mb.saturating_mul(1024 * 1024),
        None => DEFAULT_RETENTION_TRIM_THRESHOLD_BYTES,
    }
}
