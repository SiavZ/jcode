// Purpose: Collect platform memory counters and allocator observations and retain recent labeled samples.
// Invariants: Keep unavailable OS counters optional, limit history to 512 samples and estimate serialized size without buffering.
// Outbound module/file tree:
// crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_memory/allocator.rs
// ├── crates/jcode-base/src/process_memory/retention.rs
// ├── crates/jcode-base/src/process_memory/tests.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: Linux procfs [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-app-core/examples/browser_size_probe.rs
// ├── crates/jcode-app-core/src/agent/idle_hibernation.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/server/client_turn_execution.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/diagnostics.rs
// ├── crates/jcode-app-core/src/server/debug_server_memory_efficiency_tests.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/incident.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/incident/tests.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/memory.rs
// ├── crates/jcode-app-core/src/server/idle_hibernation.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/memory_monitor.rs
// ├── crates/jcode-app-core/src/server/runtime_memory_sampling.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/browser_fast.rs
// ├── crates/jcode-app-core/src/tool/browser_fast/evidence.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_actions.rs
// ├── crates/jcode-app-core/src/tool/browser_jev.rs
// ├── crates/jcode-app-core/src/tool/browser_size_tests.rs
// ├── crates/jcode-app-core/src/tool/registry_lifecycle.rs
// ├── crates/jcode-app-core/src/tool/registry_lifecycle_tests.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/manager/tools.rs
// ├── crates/jcode-base/src/process_memory/retention.rs
// ├── crates/jcode-base/src/process_memory/tests.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/runtime_memory_log/sampling.rs
// ├── crates/jcode-base/src/runtime_memory_log_tests.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/memory_profile.rs
// ├── crates/jcode-base/src/session/profile.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/session/stored_message_metadata.rs
// ├── crates/jcode-base/src/session/stored_message_metadata_tests.rs
// ├── crates/jcode-base/src/session_tests/export_sharing.rs
// ├── crates/jcode-base/src/session_tests/shared_payload.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_render_stats.rs
// ├── crates/jcode-tui/src/tui/app/debug_profile/owned.rs
// ├── crates/jcode-tui/src/tui/app/idle_heap_release/tick.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/memory_profile.rs
// └── crates/jcode-tui/src/tui/mermaid.rs
use crate::logging;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

const MAX_HISTORY_SAMPLES: usize = 512;

mod allocator;
pub use allocator::*;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ProcessMemorySnapshot {
    pub rss_bytes: Option<u64>,
    pub peak_rss_bytes: Option<u64>,
    /// Total virtual address space size, when available. Not private commit.
    pub virtual_bytes: Option<u64>,
    /// Number of OS threads (`Threads:` in `/proc/self/status`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_count: Option<u64>,
    /// Main thread stack size (`VmStk:` in `/proc/self/status`). Auxiliary
    /// thread stacks live in anonymous mappings and are not included here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_stack_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os: Option<OsProcessMemoryInfo>,
    pub allocator: AllocatorInfo,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct OsProcessMemoryInfo {
    /// Windows private committed memory (`PROCESS_MEMORY_COUNTERS_EX.PrivateUsage`).
    /// Includes nonresident memory and is not virtual address space size or RSS.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_commit_bytes: Option<u64>,
    pub pss_bytes: Option<u64>,
    /// Proportional set size of anonymous mappings (`Pss_Anon:` in
    /// smaps_rollup): heap + thread stacks + other private anon memory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pss_anon_bytes: Option<u64>,
    /// Proportional set size of file-backed mappings (`Pss_File:`): mostly
    /// the executable text/rodata and shared libraries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pss_file_bytes: Option<u64>,
    /// Proportional set size of shmem mappings (`Pss_Shmem:`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pss_shmem_bytes: Option<u64>,
    /// Bytes backed by transparent huge pages (`AnonHugePages:`); a subset of
    /// anon memory that amplifies allocator retention (one live allocation
    /// pins a whole 2MB page).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anon_huge_pages_bytes: Option<u64>,
    pub rss_anon_bytes: Option<u64>,
    pub rss_file_bytes: Option<u64>,
    pub rss_shmem_bytes: Option<u64>,
    pub private_clean_bytes: Option<u64>,
    pub private_dirty_bytes: Option<u64>,
    pub shared_clean_bytes: Option<u64>,
    pub shared_dirty_bytes: Option<u64>,
    pub swap_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProcessMemoryHistoryEntry {
    pub timestamp_ms: u128,
    pub source: String,
    pub snapshot: ProcessMemorySnapshot,
}

static MEMORY_HISTORY: OnceLock<Mutex<VecDeque<ProcessMemoryHistoryEntry>>> = OnceLock::new();

fn memory_history() -> &'static Mutex<VecDeque<ProcessMemoryHistoryEntry>> {
    MEMORY_HISTORY.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_HISTORY_SAMPLES)))
}

pub fn snapshot() -> ProcessMemorySnapshot {
    snapshot_with_source("snapshot")
}

#[cfg(target_os = "linux")]
pub fn snapshot_with_source(source: impl Into<String>) -> ProcessMemorySnapshot {
    let source = source.into();
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        logging::warn(&format!(
            "process memory snapshot source={source} missing /proc/self/status; using defaults"
        ));
        let snapshot = ProcessMemorySnapshot::default();
        record_snapshot(source, snapshot.clone());
        return snapshot;
    };

    let snapshot = ProcessMemorySnapshot {
        rss_bytes: parse_proc_status_value_bytes(&status, "VmRSS:"),
        peak_rss_bytes: parse_proc_status_value_bytes(&status, "VmHWM:"),
        virtual_bytes: parse_proc_status_value_bytes(&status, "VmSize:"),
        thread_count: parse_proc_status_count(&status, "Threads:"),
        main_stack_bytes: parse_proc_status_value_bytes(&status, "VmStk:"),
        os: read_linux_memory_info(&status),
        allocator: allocator_info(),
    };
    logging::debug(&format!(
        "process memory snapshot source={source} rss={:?} peak_rss={:?} virtual={:?} allocator={}",
        snapshot.rss_bytes,
        snapshot.peak_rss_bytes,
        snapshot.virtual_bytes,
        snapshot.allocator.name
    ));
    record_snapshot(source, snapshot.clone());
    snapshot
}

#[cfg(windows)]
pub fn snapshot_with_source(source: impl Into<String>) -> ProcessMemorySnapshot {
    let source = source.into();
    let memory = jcode_sys::windows::current_process_memory();
    let snapshot = match memory {
        Ok(counters) => windows_memory_snapshot(
            counters.working_set_bytes,
            counters.peak_working_set_bytes,
            counters.private_bytes,
        ),
        Err(error) => {
            logging::warn(&format!(
                "process memory snapshot source={source} GetProcessMemoryInfo failed: {error}"
            ));
            ProcessMemorySnapshot::default()
        }
    };
    record_snapshot(source, snapshot.clone());
    snapshot
}

#[cfg(any(windows, test))]
fn windows_memory_snapshot(rss: u64, peak_rss: u64, private_commit: u64) -> ProcessMemorySnapshot {
    ProcessMemorySnapshot {
        rss_bytes: Some(rss),
        peak_rss_bytes: Some(peak_rss),
        // GetProcessMemoryInfo reports private commit, not total virtual space.
        virtual_bytes: None,
        os: Some(OsProcessMemoryInfo {
            private_commit_bytes: Some(private_commit),
            ..OsProcessMemoryInfo::default()
        }),
        ..ProcessMemorySnapshot::default()
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn snapshot_with_source(source: impl Into<String>) -> ProcessMemorySnapshot {
    let source = source.into();
    logging::debug(&format!(
        "process memory snapshot source={source} using default non-linux implementation"
    ));
    let snapshot = ProcessMemorySnapshot::default();
    record_snapshot(source, snapshot.clone());
    snapshot
}

pub fn history(limit: usize) -> Vec<ProcessMemoryHistoryEntry> {
    let Ok(history) = memory_history().lock() else {
        logging::error("process memory history lock poisoned; returning empty history");
        return Vec::new();
    };
    history.iter().rev().take(limit).cloned().collect()
}

pub fn estimate_json_bytes<T: Serialize>(value: &T) -> usize {
    #[derive(Default)]
    struct ByteCounter {
        bytes: usize,
    }

    impl std::io::Write for ByteCounter {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.bytes = self.bytes.saturating_add(buffer.len());
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut counter = ByteCounter::default();
    serde_json::to_writer(&mut counter, value)
        .map(|()| counter.bytes)
        .unwrap_or(0)
}

mod retention;
pub use retention::*;

fn record_snapshot(source: String, snapshot: ProcessMemorySnapshot) {
    let Ok(mut history) = memory_history().lock() else {
        logging::error("process memory history lock poisoned; dropping snapshot");
        return;
    };
    if history.len() >= MAX_HISTORY_SAMPLES {
        logging::debug("process memory history full; dropping oldest snapshot");
        history.pop_front();
    }
    history.push_back(ProcessMemoryHistoryEntry {
        timestamp_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0),
        source,
        snapshot,
    });
}

#[cfg(target_os = "linux")]
fn read_linux_memory_info(status: &str) -> Option<OsProcessMemoryInfo> {
    let smaps = std::fs::read_to_string("/proc/self/smaps_rollup").ok();
    let info = OsProcessMemoryInfo {
        private_commit_bytes: None,
        pss_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "Pss:")),
        pss_anon_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "Pss_Anon:")),
        pss_file_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "Pss_File:")),
        pss_shmem_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "Pss_Shmem:")),
        anon_huge_pages_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "AnonHugePages:")),
        rss_anon_bytes: parse_proc_status_value_bytes(status, "RssAnon:"),
        rss_file_bytes: parse_proc_status_value_bytes(status, "RssFile:"),
        rss_shmem_bytes: parse_proc_status_value_bytes(status, "RssShmem:"),
        private_clean_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "Private_Clean:")),
        private_dirty_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "Private_Dirty:")),
        shared_clean_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "Shared_Clean:")),
        shared_dirty_bytes: smaps
            .as_deref()
            .and_then(|text| parse_proc_value_bytes(text, "Shared_Dirty:")),
        swap_bytes: parse_proc_status_value_bytes(status, "VmSwap:").or_else(|| {
            smaps
                .as_deref()
                .and_then(|text| parse_proc_value_bytes(text, "Swap:"))
        }),
    };

    if info.pss_bytes.is_none()
        && info.rss_anon_bytes.is_none()
        && info.rss_file_bytes.is_none()
        && info.rss_shmem_bytes.is_none()
        && info.private_clean_bytes.is_none()
        && info.private_dirty_bytes.is_none()
        && info.shared_clean_bytes.is_none()
        && info.shared_dirty_bytes.is_none()
        && info.swap_bytes.is_none()
    {
        None
    } else {
        Some(info)
    }
}

#[cfg(target_os = "linux")]
fn parse_proc_status_value_bytes(status: &str, key: &str) -> Option<u64> {
    parse_proc_value_bytes(status, key)
}

/// Parse a unit-less `/proc` counter such as `Threads:\t10`.
#[cfg(target_os = "linux")]
fn parse_proc_status_count(status: &str, key: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix(key)?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })
}

#[cfg(target_os = "linux")]
fn parse_proc_value_bytes(status: &str, key: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        let trimmed = line.trim_start();
        if !trimmed.starts_with(key) {
            return None;
        }
        let value = trimmed.trim_start_matches(key).trim();
        let mut parts = value.split_whitespace();
        let number = parts.next()?.parse::<u64>().ok()?;
        let unit = parts.next().unwrap_or("kB");
        Some(match unit {
            "kB" | "KB" | "kb" => number.saturating_mul(1024),
            "mB" | "MB" | "mb" => number.saturating_mul(1024 * 1024),
            "gB" | "GB" | "gb" => number.saturating_mul(1024 * 1024 * 1024),
            _ => number,
        })
    })
}

#[cfg(test)]
mod tests;
