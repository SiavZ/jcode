// Purpose: Set file modification times around the fourteen-day memory log retention window.
// Invariants: Delete only expired memory logs and preserve recent and unrelated files.
// Outbound module/file tree:
// crates/jcode-base/src/memory_log/tests.rs
// ├── crates/jcode-base/src/memory_log.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;
use std::time::{Duration, SystemTime};

#[test]
fn memory_log_cleanup_respects_14_day_window() {
    let dir = std::env::temp_dir().join(format!(
        "jcode-mem-cleanup-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).expect("create temp dir");

    let write = |name: &str, age_days: u64| {
        let path = dir.join(name);
        let mut f = File::create(&path).expect("create");
        f.write_all(b"{}\n").ok();
        if age_days > 0 {
            let mtime = SystemTime::now() - Duration::from_secs(age_days * 24 * 60 * 60);
            f.set_modified(mtime).expect("set mtime");
        }
        path
    };

    // 20 days old: past the 14-day window -> deleted.
    let old = write("memory-events-2000-01-01.jsonl", 20);
    // 10 days old: within the window -> kept.
    let recent = write("memory-events-2000-02-01.jsonl", 10);
    // Old, but not a memory-events file -> must be left alone here.
    let other = write("jcode-2000-01-01.log", 20);

    cleanup_old_memory_logs_in(&dir, Local::now());

    assert!(!old.exists(), "20-day-old memory log should be deleted");
    assert!(recent.exists(), "10-day-old memory log must survive");
    assert!(
        other.exists(),
        "non-memory files are out of scope for this cleanup"
    );

    fs::remove_dir_all(&dir).ok();
}
