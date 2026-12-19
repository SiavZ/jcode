// Purpose: Choose the worker count for parallel session file scans.
// Invariants: Use one worker for tiny inputs and cap concurrency by available CPUs, item count and eight workers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/session_load_threads.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/session_load_threads.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
/// Upper bound on worker threads used to parse/stat session files in parallel.
/// The session picker load is dominated by per-file IO + JSON parsing across
/// hundreds of snapshots; fanning that work out across cores turns the cold
/// `/resume` load from a serial slog into a roughly core-count-bounded scan.
pub(super) const SESSION_LOAD_MAX_THREADS: usize = 8;

/// Number of worker threads to use for a parallel pass over `item_count` items.
/// Returns 1 for tiny batches so we never pay thread-spawn overhead when there
/// is barely any work to do.
pub(super) fn session_load_thread_count(item_count: usize) -> usize {
    if item_count <= 1 {
        return 1;
    }
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    cores.clamp(1, SESSION_LOAD_MAX_THREADS).min(item_count)
}
