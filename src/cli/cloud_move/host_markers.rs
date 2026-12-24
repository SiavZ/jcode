// Purpose: Remember which hosts passed preflight and which project memory was already sent.
// Invariants: Markers are a cache. A missing or unreadable marker repeats the work.
// Outbound module/file tree:
// src/cli/cloud_move/host_markers.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: hex [runtime]
// ├── external: sha2 [runtime]
// └── external: std [runtime]
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use crate::storage;

/// `/cloud` prepares the host, then runs the move in a second process moments
/// later. Re-checking the same host and binary doubled the wait for no benefit.
const PREFLIGHT_FRESH_SECS: u64 = 120;

pub(super) fn preflight_marker() -> Option<PathBuf> {
    storage::jcode_dir()
        .ok()
        .map(|dir| dir.join("cloud-preflight-ok"))
}

pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(super) fn preflight_is_fresh(key: &str) -> bool {
    let Some(text) = preflight_marker().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return false;
    };
    let Some((stamp, stored)) = text.split_once('\n') else {
        return false;
    };
    stored == key
        && stamp
            .parse::<u64>()
            .is_ok_and(|t| now_secs().saturating_sub(t) <= PREFLIGHT_FRESH_SECS)
}

pub(super) fn record_preflight(key: &str) {
    if let Some(path) = preflight_marker() {
        let _ = std::fs::write(path, format!("{}\n{key}", now_secs()));
    }
}

fn memory_marker(host: &str, memory: &Path) -> Option<PathBuf> {
    let name = hex::encode(Sha256::digest(
        format!("{host}\n{}", memory.display()).as_bytes(),
    ));
    Some(
        storage::jcode_dir()
            .ok()?
            .join("cloud-memory-sent")
            .join(name),
    )
}

/// The receiver installs project memory only when the host has none, so a
/// copy it already accepted never needs to be sent again.
pub(super) fn memory_already_sent(host: &str, memory: &Path, bytes: &[u8]) -> bool {
    let digest = hex::encode(Sha256::digest(bytes));
    memory_marker(host, memory)
        .and_then(|marker| std::fs::read_to_string(marker).ok())
        .is_some_and(|sent| sent == digest)
}

pub(super) fn mark_memory_sent(host: &str, memory: &Path, bytes: &[u8]) {
    if let Some(marker) = memory_marker(host, memory) {
        if let Some(parent) = marker.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(marker, hex::encode(Sha256::digest(bytes)));
    }
}
