// Purpose: Carry membership, exclusions and priority through a saved login rename under the pool lock.
// Invariants: Stage replacement policy before credential publication, restore prior bytes on failure and warn if committed alias cleanup fails.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_pool_rename.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_pool_rename_tests.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/account_pool_rename.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// └── crates/jcode-base/src/auth/account_pool_rename_tests.rs
//! Preserve account-pool consent across credential rename commit boundaries.
use super::*;

pub(in crate::auth) fn save_renamed_account(
    provider: &str,
    old: &str,
    new: &str,
    save_credentials: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let _lock = super::super::account_store::lock_store(&crate::storage::jcode_dir()?, FILE_NAME)?;
    let path = path()?;
    let before = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return save_credentials(),
        Err(error) => return Err(error.into()),
    };
    let mut pool: AccountPool = serde_json::from_slice(&before)?;
    if old == new {
        return save_credentials();
    }
    let old = account_key(provider, Some(old));
    let new = account_key(provider, Some(new));
    for keys in [&mut pool.members, &mut pool.excluded] {
        keys.retain(|key| key != &new);
        for key in keys.iter_mut().filter(|key| **key == old) {
            key.clone_from(&new);
        }
    }
    pool.priorities.remove(&new);
    if let Some(priority) = pool.priorities.remove(&old) {
        pool.priorities.insert(new.clone(), priority);
    }
    // Either credential label must retain its policy if the process stops between writes.
    let mut staged = pool.clone();
    for keys in [&mut staged.members, &mut staged.excluded] {
        if let Some(index) = keys.iter().position(|key| key == &new) {
            keys.insert(index, old.clone());
        }
    }
    if let Some(priority) = pool.priorities.get(&new) {
        staged.priorities.insert(old, *priority);
    }
    staged.save()?;
    if let Err(error) = save_credentials() {
        crate::storage::write_bytes(&path, &before).map_err(|rollback| {
            anyhow::anyhow!("Account rename failed: {error}; pool restoration failed: {rollback}")
        })?;
        return Err(error);
    }
    #[cfg(all(test, unix))]
    if jcode_env::var_os("JCODE_TEST_ACCOUNT_RENAME_CLEANUP_FAILURE").is_some() {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            crate::storage::jcode_dir()?,
            std::fs::Permissions::from_mode(0o500),
        )?;
    }
    if let Err(error) = pool.save() {
        crate::logging::warn(&format!(
            "Saved {provider} account was renamed; old account-pool alias cleanup deferred: {error}"
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "account_pool_rename_tests.rs"]
mod tests;
