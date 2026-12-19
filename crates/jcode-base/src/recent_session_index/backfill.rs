// Purpose: Start a single background scan of older session metadata for the daemon.
// Invariants: Claim the worker slot atomically and release it if the thread cannot start.
// Outbound module/file tree:
// crates/jcode-base/src/recent_session_index/backfill.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session/resume_cache.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/recent_session_index/backfill.rs
// └── crates/jcode-base/src/recent_session_index.rs
/// Populate older snapshots in the daemon, never on its startup critical path.
pub fn backfill_resume_metadata_in_background() {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Err(error) = std::thread::Builder::new()
        .name("resume-index-backfill".into())
        .spawn(|| {
            if let Err(error) = crate::session::resume_cache::backfill() {
                crate::logging::warn(&format!("Resume metadata backfill failed: {error}"));
            }
        })
    {
        STARTED.store(false, std::sync::atomic::Ordering::Relaxed);
        crate::logging::warn(&format!("Cannot start resume metadata backfill: {error}"));
    }
}
