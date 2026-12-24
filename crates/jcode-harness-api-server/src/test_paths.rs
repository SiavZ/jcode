// Purpose: Name temp paths for tests.
// Invariants: Two tests of one process never share a path and a Unix socket still fits in it.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// The counter separates parallel tests: macOS clocks tick in microseconds, so
/// two of them read the same time. The time separates reused process ids. Kept
/// short because a Unix socket path holds about 100 bytes.
pub(crate) fn unique_temp_path(prefix: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    std::env::temp_dir().join(format!(
        "{prefix}-{}-{nanos:x}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

#[test]
fn parallel_tests_never_get_the_same_temp_path() {
    let paths: Vec<PathBuf> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| (0..500).map(|_| unique_temp_path("jc")).collect::<Vec<_>>()))
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    let unique: std::collections::HashSet<_> = paths.iter().collect();
    assert_eq!(unique.len(), paths.len());
}
