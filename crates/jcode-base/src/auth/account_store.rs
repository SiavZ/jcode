// Purpose: Serialize account transactions, hold process-local overrides and resolve stable record or identity pins.
// Invariants: Keep the directory pin and sidecar lock through the outer transaction. A known record mismatch cannot silently fall back to another login.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/account_store/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: hex [runtime]
// ├── external: libc [runtime]
// ├── external: sha2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-app-core/src/server/runtime_commands_helpers_01.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_pool_rename.rs
// ├── crates/jcode-base/src/auth/account_pool_rename_tests.rs
// ├── crates/jcode-base/src/auth/account_store/tests.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex/credentials.rs
// ├── crates/jcode-base/src/auth/copilot_login.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth/claude_records.rs
// ├── crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/local.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/project_trust.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/targets.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── src/cli/login/scriptable/complete_oauth.rs
// └── src/cli/login/vendor_flows.rs
use anyhow::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, RwLock};

#[derive(Default)]
struct LockOwner {
    thread: Option<std::thread::ThreadId>,
    depth: usize,
    file: Option<std::fs::File>,
}

#[derive(Default)]
struct StoreLock {
    owner: Mutex<LockOwner>,
    available: Condvar,
}

static STORE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<StoreLock>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Synchronous transaction guard. Deliberately !Send: release on the acquiring
/// thread, and never hold this guard across an await. Sidecars must never be
/// removed, since replacing the inode would split the cross-process lock.
pub(crate) struct StoreLockGuard {
    lock: Arc<StoreLock>,
    _home_pin: Option<crate::storage::JcodeDirPin>,
    _not_send: std::marker::PhantomData<std::rc::Rc<()>>,
}

/// Lock a store in the jcode home and pin that home for this thread until the
/// guard drops, so the lock, read, saved-grant home check and write of one
/// transaction all use the same directory.
pub(crate) fn lock_home_store(store_name: &str) -> Result<StoreLockGuard> {
    let (home, pin) = crate::storage::pin_jcode_dir()?;
    let mut guard = lock_store(&home, store_name)?;
    guard._home_pin = Some(pin);
    Ok(guard)
}

impl Drop for StoreLockGuard {
    fn drop(&mut self) {
        let mut owner = self.lock.owner.lock().unwrap_or_else(|e| e.into_inner());
        owner.depth -= 1;
        if owner.depth == 0 {
            // Closing the last descriptor releases flock, including on unwind.
            owner.file = None;
            owner.thread = None;
            self.lock.available.notify_one();
        }
    }
}

/// Lock one store in the jcode home directory for a complete read/modify/write
/// transaction. Nested acquisitions on the same thread are supported, including
/// load-time migration calling save. File locks also serialize independent processes.
pub(crate) fn lock_store(home: &Path, store_name: &str) -> Result<StoreLockGuard> {
    anyhow::ensure!(
        !store_name.is_empty()
            && store_name != "."
            && store_name != ".."
            && store_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.'),
        "Unsafe account store name"
    );
    std::fs::create_dir_all(home)?;
    let metadata = std::fs::symlink_metadata(home)?;
    anyhow::ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "Unsafe account store directory"
    );
    let home = std::fs::canonicalize(home)?;
    let path = home.join(format!(".{store_name}.lock"));
    let lock = STORE_LOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(path.clone())
        .or_default()
        .clone();
    let thread = std::thread::current().id();
    let mut owner = lock.owner.lock().unwrap_or_else(|e| e.into_inner());
    while owner.thread.is_some() && owner.thread != Some(thread) {
        owner = lock
            .available
            .wait(owner)
            .unwrap_or_else(|e| e.into_inner());
    }
    let first = owner.thread.is_none();
    owner.thread = Some(thread);
    owner.depth += 1;
    drop(owner);
    // Build the guard before the open, so a failed open also wakes the next waiter.
    let guard = StoreLockGuard {
        lock,
        _home_pin: None,
        _not_send: std::marker::PhantomData,
    };
    if first {
        let file = open_store_lock(&home, &path)?;
        let mut owner = guard.lock.owner.lock().unwrap_or_else(|e| e.into_inner());
        owner.file = Some(file);
    }
    Ok(guard)
}

#[cfg(unix)]
fn open_store_lock(home: &Path, path: &Path) -> Result<std::fs::File> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let directory = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(home)?;
    let metadata = directory.metadata()?;
    anyhow::ensure!(
        metadata.uid() == jcode_sys::geteuid() && metadata.mode() & 0o022 == 0,
        "Unsafe account store directory ownership or permissions"
    );
    let name = std::ffi::CString::new(path.file_name().unwrap().as_bytes())?;
    // Open relative to a pinned directory and never follow the sidecar symlink.
    let file = jcode_sys::openat(
        &directory,
        &name,
        libc::O_CREAT | libc::O_RDWR | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
        0o600,
    )?;
    let metadata = file.metadata()?;
    anyhow::ensure!(
        metadata.is_file()
            && metadata.uid() == jcode_sys::geteuid()
            && metadata.nlink() == 1
            && metadata.mode() & 0o777 == 0o600,
        "Unsafe account store lock ownership, type, links or permissions"
    );
    while let Err(error) = jcode_sys::flock(&file, libc::LOCK_EX) {
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error.into());
        }
    }
    Ok(file)
}

#[cfg(not(unix))]
fn open_store_lock(_home: &Path, path: &Path) -> Result<std::fs::File> {
    if let Ok(metadata) = std::fs::symlink_metadata(path) {
        anyhow::ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Unsafe account store lock path"
        );
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

/// Runtime (process-local) active-account overrides, keyed by provider
/// prefix ("claude", "openai", ...). Lets `/accounts switch <label>` take
/// effect immediately without rewriting the provider auth file.
///
/// Centralized here so every provider shares one mechanism instead of
/// duplicating a `static ACTIVE_ACCOUNT_OVERRIDE` per module.
static RUNTIME_ACTIVE_OVERRIDES: LazyLock<RwLock<HashMap<&'static str, String>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

pub fn set_runtime_active_override(prefix: &'static str, label: Option<String>) {
    if let Ok(mut overrides) = RUNTIME_ACTIVE_OVERRIDES.write() {
        match label {
            Some(label) => {
                overrides.insert(prefix, label);
            }
            None => {
                overrides.remove(prefix);
            }
        }
    }
}

pub fn runtime_active_override(prefix: &str) -> Option<String> {
    RUNTIME_ACTIVE_OVERRIDES
        .read()
        .ok()
        .and_then(|overrides| overrides.get(prefix).cloned())
}

mod display;
mod labels;
pub use display::*;
pub use labels::*;

/// Stable identity for a stored account: email, else the provider account id,
/// else a short sha256 prefix of the refresh token.
pub fn account_identity(
    email: Option<&str>,
    account_id: Option<&str>,
    refresh_token: &str,
) -> Option<String> {
    let non_empty = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    non_empty(email)
        .map(|email| email.to_ascii_lowercase())
        .or_else(|| non_empty(account_id).map(|id| format!("id:{id}")))
        .or_else(|| {
            let refresh = refresh_token.trim();
            (!refresh.is_empty()).then(|| {
                use sha2::{Digest, Sha256};
                let digest = Sha256::digest(refresh.as_bytes());
                format!("rt:{}", &hex::encode(digest)[..16])
            })
        })
}

/// Resolve a pin to the current label of the account it names.
///
/// Identity wins: labels are positional and shift when an earlier account is
/// removed. The label is used only when the pin has no identity, or when the
/// account at that label has no identity to compare against. A pin whose
/// identity no longer matches any account resolves to `None`.
pub fn resolve_pin<T, FLabel, FIdentity, FRecord>(
    pin: &jcode_provider_core::AccountPin,
    accounts: &[T],
    label_of: FLabel,
    identity_of: FIdentity,
    record_of: FRecord,
) -> Option<String>
where
    FLabel: Fn(&T) -> &str + Copy,
    FIdentity: Fn(&T) -> Option<String> + Copy,
    FRecord: Fn(&T) -> Option<&str>,
{
    if let Some(record_id) = pin.record_id.as_deref() {
        let mut matches = accounts
            .iter()
            .filter(|account| record_of(account) == Some(record_id));
        let account = matches.next()?;
        return matches
            .next()
            .is_none()
            .then(|| label_of(account).to_string());
    }
    if let Some(identity) = pin.identity.as_deref() {
        let mut matches = accounts
            .iter()
            .filter(|account| identity_of(account).as_deref() == Some(identity));
        if let Some(account) = matches.next() {
            return matches
                .next()
                .is_none()
                .then(|| label_of(account).to_string());
        }
        // An account at the pinned label without a stable identity cannot be
        // told apart, so accept it. Refresh-token fingerprints (`rt:`) rotate
        // with every refresh, so they are weak too. An account with a
        // different email or account id is another subscription.
        let weak = |identity: Option<&str>| identity.is_none_or(|id| id.starts_with("rt:"));
        if !weak(Some(identity)) {
            return accounts
                .iter()
                .find(|account| label_of(account) == pin.label && identity_of(account).is_none())
                .map(|account| label_of(account).to_string());
        }
        return accounts
            .iter()
            .find(|account| label_of(account) == pin.label && weak(identity_of(account).as_deref()))
            .map(|account| label_of(account).to_string());
    }
    accounts
        .iter()
        .find(|account| label_of(account) == pin.label)
        .map(|account| label_of(account).to_string())
}

/// Build a pin for the stored account at `label`, capturing its identity.
pub fn pin_for_label<T, FLabel, FIdentity, FRecord>(
    label: &str,
    accounts: &[T],
    label_of: FLabel,
    identity_of: FIdentity,
    record_of: FRecord,
    missing_message: &str,
) -> Result<jcode_provider_core::AccountPin>
where
    FLabel: Fn(&T) -> &str + Copy,
    FIdentity: Fn(&T) -> Option<String> + Copy,
    FRecord: Fn(&T) -> Option<&str>,
{
    let account = accounts
        .iter()
        .find(|account| label_of(account) == label)
        .ok_or_else(|| anyhow::anyhow!(missing_message.replace("{}", label)))?;
    Ok(jcode_provider_core::AccountPin {
        label: label.to_string(),
        identity: identity_of(account),
        record_id: record_of(account).map(str::to_string),
    })
}

/// A pinned account that no longer exists (removed or re-logged into another
/// subscription). Callers fall back to the default account and tell the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedAccountMissing(pub String);

impl std::fmt::Display for PinnedAccountMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pinned account '{}' is no longer available", self.0)
    }
}

impl std::error::Error for PinnedAccountMissing {}
#[cfg(test)]
mod tests;
