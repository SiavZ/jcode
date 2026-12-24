// Purpose: Append timestamped diagnostics with context and clean up old daily logs.
// Invariants: Flush writes and limit age-based removal to regular files matching Jcode log naming rules.
// Outbound module/file tree:
// crates/jcode-logging/src/sink.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/context.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-logging/src/sink.rs
// ├── crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-app-core/src/tool/browser/output.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev/process.rs
// ├── crates/jcode-app-core/src/tool/webfetch.rs
// ├── crates/jcode-app-core/src/tool/websearch.rs
// ├── crates/jcode-app-core/src/tool/websearch/custom.rs
// ├── crates/jcode-app-core/src/tool/websearch/results.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-logging/tests/watchdog_idle_probe.rs
// ├── crates/jcode-logging/tests/watchdog_stall_probe.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/timing.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/saved_placement.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/entry.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/warmup.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/prewarm.rs
// └── crates/jcode-tui/src/tui/ui_inline_image/prewarm_failures.rs
use super::context::context_prefix;
use chrono::Local;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

pub(super) static LOGGER: Mutex<Option<Logger>> = Mutex::new(None);

pub struct Logger {
    file: File,
}

fn log_dir() -> Option<PathBuf> {
    match jcode_storage::logs_dir() {
        Ok(dir) => Some(dir),
        Err(err) => {
            eprintln!("jcode cannot resolve log directory: {err}");
            None
        }
    }
}

impl Logger {
    pub(super) fn new() -> Option<Self> {
        let log_dir = log_dir()?;
        if let Err(err) = jcode_storage::ensure_dir(&log_dir) {
            eprintln!(
                "jcode cannot create log directory {}: {err}",
                log_dir.display()
            );
            return None;
        }

        // Use date-based log file
        let date = Local::now().format("%Y-%m-%d");
        let path = log_dir.join(format!("jcode-{}.log", date));

        match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(file) => Some(Self { file }),
            Err(err) => {
                eprintln!("jcode cannot open log file {}: {err}", path.display());
                None
            }
        }
    }

    pub(super) fn write(&mut self, level: &str, message: &str) {
        let timestamp = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let ctx = context_prefix();
        let line = format!("[{}] [{}] {}{}\n", timestamp, level, ctx, message);
        if let Err(err) = self.file.write_all(line.as_bytes()) {
            eprintln!("jcode logger write failed: {err}");
            return;
        }
        if let Err(err) = self.file.flush() {
            eprintln!("jcode logger flush failed: {err}");
        }
    }
}

/// Log an info message
#[expect(
    clippy::collapsible_if,
    reason = "Logger lock + optional logger branching is intentionally straightforward"
)]
pub fn info(message: &str) {
    if let Ok(mut guard) = LOGGER.lock() {
        if let Some(logger) = guard.as_mut() {
            logger.write("INFO", message);
        }
    }
}

/// Log an error message
#[expect(
    clippy::collapsible_if,
    reason = "Logger lock + optional logger branching is intentionally straightforward"
)]
pub fn error(message: &str) {
    if let Ok(mut guard) = LOGGER.lock() {
        if let Some(logger) = guard.as_mut() {
            logger.write("ERROR", message);
        }
    }
}

/// Log a warning message
#[expect(
    clippy::collapsible_if,
    reason = "Logger lock + optional logger branching is intentionally straightforward"
)]
pub fn warn(message: &str) {
    if let Ok(mut guard) = LOGGER.lock() {
        if let Some(logger) = guard.as_mut() {
            logger.write("WARN", message);
        }
    }
}

/// Truncate a value for inclusion in a log line, appending an ellipsis marker
/// with the original length when cut. Char-boundary safe. Use this for
/// payload-bearing values (event debug dumps, request bodies) so a routine
/// warning cannot flood the log with a multi-kilobyte line.
pub fn truncate_for_log(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let truncated: String = value.chars().take(max_chars).collect();
    format!("{}… [{} chars total]", truncated, value.chars().count())
}

/// Log a debug message (only if JCODE_TRACE is set)
#[expect(
    clippy::collapsible_if,
    reason = "Debug logging keeps env gating and logger access explicit"
)]
pub fn debug(message: &str) {
    if jcode_env::var("JCODE_TRACE").is_ok() {
        if let Ok(mut guard) = LOGGER.lock() {
            if let Some(logger) = guard.as_mut() {
                logger.write("DEBUG", message);
            }
        }
    }
}

/// Log a tool call
#[expect(
    clippy::collapsible_if,
    reason = "Logger lock + optional logger branching is intentionally straightforward"
)]
pub fn tool_call(name: &str, input: &str, output: &str) {
    let msg = format!(
        "TOOL[{}] input={} output={}",
        name,
        truncate(input, 200),
        truncate(output, 500)
    );
    if let Ok(mut guard) = LOGGER.lock() {
        if let Some(logger) = guard.as_mut() {
            logger.write("TOOL", &msg);
        }
    }
}

/// Log a crash/panic for auto-debug
#[expect(
    clippy::collapsible_if,
    reason = "Logger lock + optional logger branching is intentionally straightforward"
)]
pub fn crash(error: &str, context: &str) {
    let msg = format!("CRASH: {} | Context: {}", error, context);
    if let Ok(mut guard) = LOGGER.lock() {
        if let Some(logger) = guard.as_mut() {
            logger.write("CRASH", &msg);
        }
    }
}

/// Get path to today's log file
pub fn log_path() -> Option<PathBuf> {
    let log_dir = log_dir()?;
    let date = Local::now().format("%Y-%m-%d");
    Some(log_dir.join(format!("jcode-{}.log", date)))
}

/// Remove daily `jcode-*.log` / `jcode-desktop-*.log` files older than 7 days.
///
/// Scoped deliberately to the date-stamped log files this logger produces. The
/// log directory also holds non-log data (e.g. `memory/`, `memory-events-*.jsonl`)
/// that must NOT be touched here, so we never blanket-delete by mtime.
pub fn cleanup_old_logs() {
    if let Some(log_dir) = log_dir() {
        cleanup_old_logs_in(&log_dir, Local::now());
    }
}

/// Core of [`cleanup_old_logs`], parameterized on the directory and "now" so it
/// can be unit-tested without touching the real log directory or process env.
fn cleanup_old_logs_in(log_dir: &std::path::Path, now: chrono::DateTime<Local>) {
    let Ok(entries) = fs::read_dir(log_dir) else {
        return;
    };
    let cutoff = now - chrono::Duration::days(7);
    for entry in entries.flatten() {
        // Only consider our own date-stamped log files.
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let is_jcode_log = (name.starts_with("jcode-") || name.starts_with("jcode-desktop-"))
            && name.ends_with(".log");
        if !is_jcode_log {
            continue;
        }

        if let Ok(metadata) = entry.metadata()
            && metadata.is_file()
            && let Ok(modified) = metadata.modified()
        {
            let modified: chrono::DateTime<Local> = modified.into();
            if modified < cutoff
                && let Err(err) = fs::remove_file(entry.path())
            {
                eprintln!("jcode logger cleanup failed: {err}");
            }
        }
    }
}

pub(super) fn truncate(s: &str, max_len: usize) -> String {
    if s.len() > max_len {
        format!("{}...", jcode_core::util::truncate_str(s, max_len))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_removes_only_old_jcode_logs() {
        use std::time::{Duration, SystemTime};

        let dir = std::env::temp_dir().join(format!(
            "jcode-log-cleanup-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("create temp log dir");

        let old_mtime = SystemTime::now() - Duration::from_secs(60 * 60 * 24 * 30); // 30 days

        let write = |name: &str, age_old: bool| {
            let path = dir.join(name);
            let mut f = File::create(&path).expect("create file");
            f.write_all(b"x").ok();
            if age_old {
                f.set_modified(old_mtime).expect("set mtime");
            }
            path
        };

        // Old log files that SHOULD be deleted.
        let old_log = write("jcode-2000-01-01.log", true);
        let old_desktop = write("jcode-desktop-2000-01-01.log", true);
        // Recent log file that SHOULD survive.
        let new_log = write("jcode-2099-01-01.log", false);
        // Non-log data that SHOULD survive even though it is old.
        let old_memory = write("memory-events-2000-01-01.jsonl", true);
        let old_other = write("notes-2000-01-01.txt", true);
        // A subdirectory (e.g. `memory/`) must never be removed.
        let subdir = dir.join("memory");
        fs::create_dir_all(&subdir).expect("create subdir");

        cleanup_old_logs_in(&dir, Local::now());

        assert!(!old_log.exists(), "old jcode log should be deleted");
        assert!(!old_desktop.exists(), "old desktop log should be deleted");
        assert!(new_log.exists(), "recent jcode log must survive");
        assert!(old_memory.exists(), "memory-events jsonl must survive");
        assert!(old_other.exists(), "unrelated files must survive");
        assert!(subdir.is_dir(), "subdirectories must survive");

        fs::remove_dir_all(&dir).ok();
    }
}
