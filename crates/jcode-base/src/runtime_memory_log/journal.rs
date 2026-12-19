// Purpose: Read sampling configuration, append client and server JSONL samples and prune dated logs.
// Invariants: Clamp configured intervals and prune only files belonging to the matching log family.
// Outbound module/file tree:
// crates/jcode-base/src/runtime_memory_log/journal.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/runtime_memory_log/journal.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/runtime_memory_log_tests.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
use super::*;

const DEFAULT_PROCESS_INTERVAL_SECS: u64 = 60;
const MIN_PROCESS_INTERVAL_SECS: u64 = 15;
const DEFAULT_ATTRIBUTION_INTERVAL_SECS: u64 = 15 * 60;
const MIN_ATTRIBUTION_INTERVAL_SECS: u64 = 60;
const DEFAULT_ATTRIBUTION_MIN_SPACING_SECS: u64 = 30;
const MIN_ATTRIBUTION_MIN_SPACING_SECS: u64 = 5;
const DEFAULT_EVENT_PROCESS_MIN_SPACING_SECS: u64 = 5;
const MIN_EVENT_PROCESS_MIN_SPACING_SECS: u64 = 1;
const DEFAULT_PSS_DELTA_THRESHOLD_MB: u64 = 16;
const DEFAULT_ATTRIBUTION_JSON_DELTA_THRESHOLD_MB: u64 = 4;
const MAX_SERVER_LOG_FILES: usize = 90;
const SERVER_LOG_FILE_PREFIX: &str = "server-runtime-memory-";
const SERVER_LOG_FILE_SUFFIX: &str = ".jsonl";
const DEFAULT_CLIENT_PROCESS_INTERVAL_SECS: u64 = 5 * 60;
const DEFAULT_CLIENT_ATTRIBUTION_INTERVAL_SECS: u64 = 15 * 60;
const DEFAULT_CLIENT_ATTRIBUTION_MIN_SPACING_SECS: u64 = 30;
const DEFAULT_CLIENT_EVENT_PROCESS_MIN_SPACING_SECS: u64 = 15;
const DEFAULT_CLIENT_PSS_DELTA_THRESHOLD_MB: u64 = 8;
const DEFAULT_CLIENT_ATTRIBUTION_JSON_DELTA_THRESHOLD_MB: u64 = 2;
const MAX_CLIENT_LOG_FILES: usize = 90;
const CLIENT_LOG_FILE_PREFIX: &str = "client-runtime-memory-";
const CLIENT_LOG_FILE_SUFFIX: &str = ".jsonl";
pub fn server_logging_enabled() -> bool {
    match jcode_env::var("JCODE_RUNTIME_MEMORY_LOG") {
        Ok(value) => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        ),
        Err(_) => true,
    }
}

pub fn server_logging_config() -> RuntimeMemoryLogConfig {
    let legacy_interval_secs = env_u64("JCODE_RUNTIME_MEMORY_LOG_INTERVAL_SECS");
    let process_interval_secs = env_u64("JCODE_RUNTIME_MEMORY_LOG_PROCESS_INTERVAL_SECS")
        .or(legacy_interval_secs)
        .filter(|value| *value >= MIN_PROCESS_INTERVAL_SECS)
        .unwrap_or(DEFAULT_PROCESS_INTERVAL_SECS);
    let attribution_interval_secs = env_u64("JCODE_RUNTIME_MEMORY_LOG_ATTRIBUTION_INTERVAL_SECS")
        .or_else(|| legacy_interval_secs.map(|value| value.saturating_mul(3)))
        .filter(|value| *value >= MIN_ATTRIBUTION_INTERVAL_SECS)
        .unwrap_or(DEFAULT_ATTRIBUTION_INTERVAL_SECS);
    let attribution_min_spacing_secs =
        env_u64("JCODE_RUNTIME_MEMORY_LOG_ATTRIBUTION_MIN_SPACING_SECS")
            .filter(|value| *value >= MIN_ATTRIBUTION_MIN_SPACING_SECS)
            .unwrap_or(DEFAULT_ATTRIBUTION_MIN_SPACING_SECS);
    let event_process_min_spacing_secs =
        env_u64("JCODE_RUNTIME_MEMORY_LOG_EVENT_PROCESS_MIN_SPACING_SECS")
            .filter(|value| *value >= MIN_EVENT_PROCESS_MIN_SPACING_SECS)
            .unwrap_or(DEFAULT_EVENT_PROCESS_MIN_SPACING_SECS);
    let pss_delta_threshold_bytes = env_u64("JCODE_RUNTIME_MEMORY_LOG_PSS_DELTA_THRESHOLD_MB")
        .unwrap_or(DEFAULT_PSS_DELTA_THRESHOLD_MB)
        .saturating_mul(1024 * 1024);
    let attribution_json_delta_threshold_bytes =
        env_u64("JCODE_RUNTIME_MEMORY_LOG_ATTRIBUTION_JSON_DELTA_THRESHOLD_MB")
            .unwrap_or(DEFAULT_ATTRIBUTION_JSON_DELTA_THRESHOLD_MB)
            .saturating_mul(1024 * 1024);

    RuntimeMemoryLogConfig {
        process_interval: Duration::from_secs(process_interval_secs),
        attribution_interval: Duration::from_secs(attribution_interval_secs),
        attribution_min_spacing: Duration::from_secs(attribution_min_spacing_secs),
        event_process_min_spacing: Duration::from_secs(event_process_min_spacing_secs),
        pss_delta_threshold_bytes,
        attribution_json_delta_threshold_bytes,
    }
}

pub fn client_logging_enabled() -> bool {
    match jcode_env::var("JCODE_CLIENT_RUNTIME_MEMORY_LOG") {
        Ok(value) => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        ),
        Err(_) => server_logging_enabled(),
    }
}

pub fn client_logging_config() -> RuntimeMemoryLogConfig {
    let process_interval_secs = env_u64("JCODE_CLIENT_RUNTIME_MEMORY_LOG_PROCESS_INTERVAL_SECS")
        .filter(|value| *value >= MIN_PROCESS_INTERVAL_SECS)
        .unwrap_or(DEFAULT_CLIENT_PROCESS_INTERVAL_SECS);
    let attribution_interval_secs =
        env_u64("JCODE_CLIENT_RUNTIME_MEMORY_LOG_ATTRIBUTION_INTERVAL_SECS")
            .filter(|value| *value >= MIN_ATTRIBUTION_INTERVAL_SECS)
            .unwrap_or(DEFAULT_CLIENT_ATTRIBUTION_INTERVAL_SECS);
    let attribution_min_spacing_secs =
        env_u64("JCODE_CLIENT_RUNTIME_MEMORY_LOG_ATTRIBUTION_MIN_SPACING_SECS")
            .filter(|value| *value >= MIN_ATTRIBUTION_MIN_SPACING_SECS)
            .unwrap_or(DEFAULT_CLIENT_ATTRIBUTION_MIN_SPACING_SECS);
    let event_process_min_spacing_secs =
        env_u64("JCODE_CLIENT_RUNTIME_MEMORY_LOG_EVENT_PROCESS_MIN_SPACING_SECS")
            .filter(|value| *value >= MIN_EVENT_PROCESS_MIN_SPACING_SECS)
            .unwrap_or(DEFAULT_CLIENT_EVENT_PROCESS_MIN_SPACING_SECS);
    let pss_delta_threshold_bytes =
        env_u64("JCODE_CLIENT_RUNTIME_MEMORY_LOG_PSS_DELTA_THRESHOLD_MB")
            .unwrap_or(DEFAULT_CLIENT_PSS_DELTA_THRESHOLD_MB)
            .saturating_mul(1024 * 1024);
    let attribution_json_delta_threshold_bytes =
        env_u64("JCODE_CLIENT_RUNTIME_MEMORY_LOG_ATTRIBUTION_JSON_DELTA_THRESHOLD_MB")
            .unwrap_or(DEFAULT_CLIENT_ATTRIBUTION_JSON_DELTA_THRESHOLD_MB)
            .saturating_mul(1024 * 1024);

    RuntimeMemoryLogConfig {
        process_interval: Duration::from_secs(process_interval_secs),
        attribution_interval: Duration::from_secs(attribution_interval_secs),
        attribution_min_spacing: Duration::from_secs(attribution_min_spacing_secs),
        event_process_min_spacing: Duration::from_secs(event_process_min_spacing_secs),
        pss_delta_threshold_bytes,
        attribution_json_delta_threshold_bytes,
    }
}

pub fn server_logs_dir() -> Result<PathBuf> {
    Ok(crate::storage::logs_dir()?.join("memory"))
}

pub fn current_server_log_path() -> Result<PathBuf> {
    server_log_path_for(Utc::now())
}

pub fn current_client_log_path() -> Result<PathBuf> {
    client_log_path_for(Utc::now())
}

pub fn append_server_sample(sample: &ServerRuntimeMemorySample) -> Result<PathBuf> {
    let path = current_server_log_path()?;
    crate::storage::append_json_line_fast(&path, sample)?;
    Ok(path)
}

pub fn append_client_sample(sample: &ClientRuntimeMemorySample) -> Result<PathBuf> {
    let path = current_client_log_path()?;
    crate::storage::append_json_line_fast(&path, sample)?;
    Ok(path)
}

pub fn prune_old_server_logs() -> Result<usize> {
    let dir = server_logs_dir()?;
    if !dir.exists() {
        return Ok(0);
    }

    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_server_log_file(path))
        .collect();
    files.sort();

    if files.len() <= MAX_SERVER_LOG_FILES {
        return Ok(0);
    }

    let remove_count = files.len() - MAX_SERVER_LOG_FILES;
    let mut removed = 0;
    for path in files.into_iter().take(remove_count) {
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

pub fn prune_old_client_logs() -> Result<usize> {
    let dir = server_logs_dir()?;
    if !dir.exists() {
        return Ok(0);
    }

    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_client_log_file(path))
        .collect();
    files.sort();

    if files.len() <= MAX_CLIENT_LOG_FILES {
        return Ok(0);
    }

    let remove_count = files.len() - MAX_CLIENT_LOG_FILES;
    let mut removed = 0;
    for path in files.into_iter().take(remove_count) {
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

fn env_u64(name: &str) -> Option<u64> {
    jcode_env::var(name).ok()?.parse::<u64>().ok()
}

fn server_log_path_for(now: chrono::DateTime<Utc>) -> Result<PathBuf> {
    let dir = server_logs_dir()?;
    let date = now.format("%Y-%m-%d");
    Ok(dir.join(format!(
        "{SERVER_LOG_FILE_PREFIX}{date}{SERVER_LOG_FILE_SUFFIX}"
    )))
}

fn client_log_path_for(now: chrono::DateTime<Utc>) -> Result<PathBuf> {
    let dir = server_logs_dir()?;
    let date = now.format("%Y-%m-%d");
    Ok(dir.join(format!(
        "{CLIENT_LOG_FILE_PREFIX}{date}{CLIENT_LOG_FILE_SUFFIX}"
    )))
}

fn is_server_log_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .map(|name| {
            name.starts_with(SERVER_LOG_FILE_PREFIX) && name.ends_with(SERVER_LOG_FILE_SUFFIX)
        })
        .unwrap_or(false)
}

fn is_client_log_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .map(|name| {
            name.starts_with(CLIENT_LOG_FILE_PREFIX) && name.ends_with(CLIENT_LOG_FILE_SUFFIX)
        })
        .unwrap_or(false)
}
