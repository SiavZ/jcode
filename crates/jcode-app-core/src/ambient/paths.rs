// Purpose: Resolve ambient state, schedule, lock and transcript locations under Jcode storage.
// Invariants: Create the ambient and transcript directories as needed and propagate filesystem errors.
// Outbound module/file tree:
// crates/jcode-app-core/src/ambient/paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/ambient/paths.rs
// ├── crates/jcode-app-core/src/ambient.rs
// ├── crates/jcode-app-core/src/ambient/directives.rs
// ├── crates/jcode-app-core/src/ambient/manager.rs
// ├── crates/jcode-app-core/src/ambient/persistence.rs
// └── crates/jcode-app-core/src/ambient/workflow_mirror.rs
use anyhow::Result;
use std::path::PathBuf;

use crate::storage;

// ---------------------------------------------------------------------------
// Storage paths
// ---------------------------------------------------------------------------

pub(super) fn ambient_dir() -> Result<PathBuf> {
    let dir = storage::jcode_dir()?.join("ambient");
    storage::ensure_dir(&dir)?;
    Ok(dir)
}

pub(super) fn state_path() -> Result<PathBuf> {
    Ok(ambient_dir()?.join("state.json"))
}

pub(super) fn queue_path() -> Result<PathBuf> {
    Ok(ambient_dir()?.join("queue.json"))
}

pub(super) fn lock_path() -> Result<PathBuf> {
    Ok(ambient_dir()?.join("ambient.lock"))
}

pub(super) fn transcripts_dir() -> Result<PathBuf> {
    let dir = ambient_dir()?.join("transcripts");
    storage::ensure_dir(&dir)?;
    Ok(dir)
}
