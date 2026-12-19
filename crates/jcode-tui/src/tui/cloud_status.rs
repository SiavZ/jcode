// Purpose: Refresh cloud machine statistics and workspace directories for cached widget reads.
// Invariants: Validate each sample independently, mark stale directory data and preserve the last successful values.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/cloud_directories_probe.py
// ├── crates/jcode-tui/src/tui/cloud_directories_probe_tests.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_git/transport.rs
// ├── crates/jcode-tui/src/tui/cloud_status/tests.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── external: Linux [runtime]
// ├── external: python3 [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/cloud_git_stderr_tests.rs
// ├── crates/jcode-tui/src/tui/cloud_status/tests.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_directories.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_footer_tests.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/cloud_directories.rs
// └── crates/jcode-tui/tests/cloud_widget_api.rs
//! Read-only native SSH machine telemetry. Rendering only clones a cached snapshot.
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, PartialEq)]
pub enum CloudProbeState {
    Loading,
    Ready,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CloudStatusInfo {
    pub host: String,
    pub remote_dir: String,
    pub local_dir: Option<String>,
    pub local_is_source: bool,
    pub started_at: SystemTime,
    pub last_success: Option<SystemTime>,
    pub probe_duration_ms: Option<u64>,
    pub state: CloudProbeState,
    pub machine: Option<CloudMachineStats>,
    pub last_transfer_at: Option<String>,
    pub directories: Option<CloudDirectorySnapshot>,
    pub directories_stale: bool,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Deserialize)]
pub struct CloudDirectorySnapshot {
    pub entries: Vec<CloudDirectoryEntry>,
    pub truncated: bool,
    pub current_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Deserialize)]
pub struct CloudDirectoryEntry {
    pub path: String,
    pub agents: usize,
    pub busy: usize,
}

const DIRECTORIES_PROBE: &str = include_str!("cloud_directories_probe.py");

fn directories_script(session_id: Option<&str>) -> String {
    let hint = session_id.unwrap_or("").replace('\'', "'\\''");
    format!(
        "python3 - \"$1\" '{hint}' <<'JCODE_DIRECTORIES_PY'\n{DIRECTORIES_PROBE}\nJCODE_DIRECTORIES_PY\n"
    )
}

fn parse_directories(bytes: &[u8]) -> Option<CloudDirectorySnapshot> {
    let snapshot: CloudDirectorySnapshot = match serde_json::from_slice(bytes) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            crate::logging::debug(&format!("Cloud directory response rejected: {error}"));
            return None;
        }
    };
    if snapshot.entries.len() > 4096
        || snapshot.entries.iter().any(|entry| {
            entry.path.is_empty() || entry.path.len() > 16384 || entry.busy > entry.agents
        })
    {
        return None;
    }
    Some(snapshot)
}

fn apply_directories(info: &mut CloudStatusInfo, snapshot: Option<CloudDirectorySnapshot>) {
    info.directories_stale = snapshot.is_none();
    if let Some(snapshot) = snapshot {
        info.directories = Some(snapshot);
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CloudMachineStats {
    pub hostname: Option<String>,
    pub cpu_percent: Option<f64>,
    pub cpu_count: Option<u32>,
    pub memory_total_bytes: Option<u64>,
    pub memory_available_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
    pub disk_available_bytes: Option<u64>,
    pub uptime_secs: Option<u64>,
}

// NUL separates independent sources. Missing tools/files only remove their own fields.
const SCRIPT: &str = r#"
export LC_ALL=C
printf 'jcode-machine-v1\000'
hostname 2>/dev/null || :
printf '\000'
awk '/^cpu/ {print}' /proc/stat 2>/dev/null || :
printf '\000'
cat /proc/meminfo 2>/dev/null || :
printf '\000'
df -Pk -- "$1" 2>/dev/null | awk 'NR == 2 {print $2, $4}'
printf '\000'
cat /proc/uptime 2>/dev/null || :
printf '\000'
"#;

#[derive(Debug, Clone, Copy, PartialEq)]
struct CpuTicks {
    total: u64,
    idle: u64,
}

fn cpu_percent(previous: CpuTicks, current: CpuTicks) -> Option<f64> {
    let total = current.total.checked_sub(previous.total)?;
    let idle = current.idle.checked_sub(previous.idle)?;
    if total == 0 || idle > total {
        return None;
    }
    Some((total - idle) as f64 * 100.0 / total as f64)
}

fn parse(
    bytes: &[u8],
    previous: Option<CpuTicks>,
) -> Option<(CloudMachineStats, Option<CpuTicks>)> {
    let fields: Vec<_> = bytes.split(|b| *b == 0).collect();
    if fields.len() != 7 || fields[0] != b"jcode-machine-v1" || !fields[6].is_empty() {
        return None;
    }
    let mut stats = CloudMachineStats {
        hostname: std::str::from_utf8(fields[1])
            .ok()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            .map(str::to_owned),
        ..Default::default()
    };
    let mut ticks = None;
    if let Ok(text) = std::str::from_utf8(fields[2]) {
        let mut count = 0u32;
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let Some(name) = words.next() else { continue };
            if name == "cpu" {
                let values: Option<Vec<u64>> = words.take(8).map(|s| s.parse().ok()).collect();
                if let Some(v) = values.filter(|v| v.len() >= 4) {
                    ticks = v
                        .iter()
                        .try_fold(0u64, |sum, v| sum.checked_add(*v))
                        .and_then(|total| {
                            Some(CpuTicks {
                                total,
                                idle: v[3].checked_add(*v.get(4).unwrap_or(&0))?,
                            })
                        });
                }
            } else if name
                .strip_prefix("cpu")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
            {
                count = count.saturating_add(1);
            }
        }
        stats.cpu_count = (count > 0).then_some(count);
    }
    stats.cpu_percent = previous.zip(ticks).and_then(|(a, b)| cpu_percent(a, b));
    if let Ok(text) = std::str::from_utf8(fields[3]) {
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let key = words.next();
            let value = words.next().and_then(|s| s.parse::<u64>().ok());
            let value = if words.next() == Some("kB") {
                value.and_then(|v| v.checked_mul(1024))
            } else {
                None
            };
            match key {
                Some("MemTotal:") => stats.memory_total_bytes = value,
                Some("MemAvailable:") => stats.memory_available_bytes = value,
                _ => {}
            }
        }
    }
    if let Ok(text) = std::str::from_utf8(fields[4]) {
        let mut words = text.split_whitespace();
        stats.disk_total_bytes = words
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|n| n.checked_mul(1024));
        stats.disk_available_bytes = words
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|n| n.checked_mul(1024));
    }
    stats.uptime_secs = std::str::from_utf8(fields[5])
        .ok()
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| {
            let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
            if !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            whole.parse().ok()
        });
    Some((stats, ticks))
}

fn apply_result(
    info: &mut CloudStatusInfo,
    result: Option<CloudMachineStats>,
    elapsed: Duration,
    now: SystemTime,
) {
    info.probe_duration_ms = Some(elapsed.as_millis().min(u64::MAX as u128) as u64);
    if let Some(machine) = result {
        info.machine = Some(machine);
        info.last_success = Some(now);
        info.state = CloudProbeState::Ready;
    } else {
        // Keep last_success and machine to let the UI show explicitly stale values.
        info.state = CloudProbeState::Unavailable;
    }
}

#[cfg(not(test))]
pub(crate) fn gather(session_id: Option<String>) -> Option<CloudStatusInfo> {
    use std::sync::{Arc, Mutex, OnceLock};
    static SESSION_HINT: OnceLock<Arc<Mutex<Option<String>>>> = OnceLock::new();
    let hint = SESSION_HINT.get_or_init(|| Arc::new(Mutex::new(None)));
    *hint.lock().unwrap_or_else(|e| e.into_inner()) = session_id;
    let host = super::ssh_remote_host()?;
    if host.is_empty()
        || host.starts_with('-')
        || host.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    static CACHE: OnceLock<Arc<Mutex<CloudStatusInfo>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        let remote_dir = jcode_env::var("JCODE_SSH_WORKING_DIR").unwrap_or_default();
        let cache = Arc::new(Mutex::new(CloudStatusInfo {
            host: host.clone(),
            remote_dir: remote_dir.clone(),
            local_dir: jcode_env::var("JCODE_SSH_LOCAL_WORKING_DIR").ok(),
            local_is_source: jcode_env::var("JCODE_SSH_LOCAL_IS_SOURCE").as_deref() == Ok("1"),
            started_at: SystemTime::now(),
            last_success: None,
            probe_duration_ms: None,
            state: CloudProbeState::Loading,
            machine: None,
            last_transfer_at: jcode_env::var("JCODE_SSH_LAST_TRANSFER_AT").ok(),
            directories: None,
            directories_stale: false,
        }));
        let output = cache.clone();
        let current_session = hint.clone();
        let config = jcode_env::var_os("JCODE_SSH_CONFIG").map(std::path::PathBuf::from);
        std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                output.lock().unwrap_or_else(|e| e.into_inner()).state =
                    CloudProbeState::Unavailable;
                crate::bus::Bus::global().publish(crate::bus::BusEvent::GitInfoRefreshed);
                return;
            };
            runtime.block_on(async move {
                let mut previous = None;
                loop {
                    let start = std::time::Instant::now();
                    let response = super::cloud_git::bounded_output_for(
                        super::cloud_git::script_command(
                            Some(&host),
                            config.as_deref(),
                            &remote_dir,
                            SCRIPT,
                        ),
                        Duration::from_secs(12),
                        256 * 1024,
                        super::cloud_git::WorkspaceOperation::CloudStatus,
                    )
                    .await;
                    let parsed = response
                        .filter(|(status, _)| status.success())
                        .and_then(|(_, bytes)| parse(&bytes, previous));
                    let machine = parsed.map(|(machine, ticks)| {
                        previous = ticks;
                        machine
                    });
                    apply_result(
                        &mut output.lock().unwrap_or_else(|e| e.into_inner()),
                        machine,
                        start.elapsed(),
                        SystemTime::now(),
                    );
                    let session_hint = current_session
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let directory_response = super::cloud_git::bounded_output_for(
                        super::cloud_git::script_command(
                            Some(&host),
                            config.as_deref(),
                            &remote_dir,
                            &directories_script(session_hint.as_deref()),
                        ),
                        Duration::from_secs(8),
                        1024 * 1024,
                        super::cloud_git::WorkspaceOperation::CloudStatusDirectories,
                    )
                    .await;
                    let directories = directory_response
                        .filter(|(status, _)| status.success())
                        .and_then(|(_, bytes)| parse_directories(&bytes));
                    apply_directories(
                        &mut output.lock().unwrap_or_else(|e| e.into_inner()),
                        directories,
                    );
                    crate::bus::Bus::global().publish(crate::bus::BusEvent::GitInfoRefreshed);
                    super::cloud_git::wait_for_next_probe().await;
                }
            });
        });
        cache
    });
    Some(cache.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

#[cfg(test)]
pub(crate) fn gather(_session_id: Option<String>) -> Option<CloudStatusInfo> {
    None
}

#[cfg(test)]
#[path = "cloud_directories_probe_tests.rs"]
mod directories_probe_tests;

#[cfg(test)]
mod tests;
