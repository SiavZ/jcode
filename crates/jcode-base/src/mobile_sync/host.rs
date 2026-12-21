// Purpose: Identify cloud and local session sources and select a hostname for sync and local claims.
// Invariants: Use managed runtime markers for cloud detection and discard blank hostnames after trimming.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/host.rs
// ├── crates/jcode-base/src/logging.rs
// └── crates/jcode-env/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_sync/host.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
use std::path::Path;

/// `cloud` when running on a Jcode Cloud machine, `local` otherwise.
pub fn session_source() -> &'static str {
    if jcode_env::var_os("JCODE_CLOUD_ENV_SESSION").is_some()
        || jcode_env::var_os("JCODE_CLOUD_MACHINE").is_some()
        || jcode_env::var("JCODE_SERVER_NAME").as_deref() == Ok("jcode-cloud")
        || Path::new("/opt/jcode-cloud/ready").exists()
    {
        "cloud"
    } else {
        "local"
    }
}

pub(crate) fn host_name() -> Option<String> {
    jcode_env::var_os("HOSTNAME")
        .map(|value| value.to_string_lossy().into_owned())
        .or_else(|| match std::fs::read_to_string("/etc/hostname") {
            Ok(value) => Some(value),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                crate::logging::debug(&format!("Mobile hostname unavailable: {error}"));
                None
            }
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Presence and layout must use exactly the same machine identifier.
pub(crate) fn machine_name() -> String {
    host_name().unwrap_or_else(|| "computer".to_string())
}
