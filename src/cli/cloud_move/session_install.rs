// Purpose: Copy received session files and memory into the local store.
// Invariants: A session is resolved by name or id before any path is built.
// Outbound module/file tree:
// src/cli/cloud_move/session_install.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/cloud_move.rs
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

use super::install_todo_state;
use crate::{session, storage};

pub(super) fn resolve_session_id(session_ref: Option<&str>) -> Result<String> {
    if let Some(reference) = session_ref.filter(|s| !s.trim().is_empty()) {
        if storage::read_session_lease(reference).is_some() {
            return Ok(reference.to_string());
        }
        return session::find_session_by_name_or_id(reference);
    }
    if let Ok(id) = jcode_env::var("JCODE_SESSION_ID")
        && !id.trim().is_empty()
    {
        return Ok(id);
    }
    bail!(
        "no session given: pass --session <id> (inside a jcode agent shell JCODE_SESSION_ID is used)"
    )
}

pub(super) fn install_session(sess: &session::Session, stage: &Path) -> Result<()> {
    let path = session::session_path(&sess.id)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Replace snapshot and drop the old journal: the incoming snapshot is
    // the complete, newer transcript.
    let journal = session::session_journal_path_from_snapshot(&path);
    storage::write_json(&path, sess)?;
    if let Err(error) = std::fs::remove_file(&journal)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error).context("could not retire the previous session journal");
    }
    install_todo_state(&sess.id, stage)?;
    if let Ok(limits) = std::fs::read(stage.join("limits.json")) {
        crate::usage::import_limits_snapshot(&limits);
    }
    let memory = stage.join("project_memory.json");
    if memory.is_file()
        && let Some(dir) = sess.working_dir.as_deref()
    {
        let dest = crate::memory::project_memory_file(Path::new(dir))?;
        if !dest.exists() {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&memory, dest)?;
        }
    }
    Ok(())
}

pub(super) fn inbox_dir() -> Result<PathBuf> {
    Ok(storage::jcode_dir()?.join("cloud_inbox"))
}
