// Purpose: Record a pending return on the host and complete it.
// Invariants: The state file is private and its session id cannot leave the state folder.
// Outbound module/file tree:
// src/cli/cloud_move/return_state.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// └── src/cli/cloud_group.rs
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::{Path, PathBuf};

use super::group;
use crate::storage;

pub(super) fn return_state_path(session_id: &str, epoch: u64, name: &str) -> Result<PathBuf> {
    if session_id.is_empty()
        || !session_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        bail!("invalid cloud return session id");
    }
    Ok(storage::jcode_dir()?
        .join("cloud-returns")
        .join(session_id)
        .join(epoch.to_string())
        .join(name))
}

pub(super) fn write_return_state(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("return state has no parent")?;
    std::fs::create_dir_all(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

pub(super) fn complete_return(session_id: &str, epoch: u64) -> Result<()> {
    group::reject_member_return(session_id)?;
    let _migration_lock = group::lock_sessions(&[session_id.to_owned()])?;
    let lease = storage::read_session_lease(session_id).context("missing cloud session lease")?;
    if lease.epoch != epoch
        || !matches!(
            lease.away_host.as_deref(),
            Some("return-pending" | "returned-complete")
        )
    {
        bail!("cloud return completion has a stale epoch or owner");
    }
    storage::write_session_lease(&storage::SessionLease {
        away_host: Some("returned-complete".to_string()),
        ..lease
    })
}
