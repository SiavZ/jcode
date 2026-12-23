// Purpose: Read, lock and atomically replace server-specific OAuth grants with legacy URL fallback.
// Invariants: Validate storage ownership and permissions, redact debug output and advance generations to fence stale writes on logout.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth/resource.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── crates/jcode-base/src/mcp/oauth_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: chrono [runtime]
// ├── external: jcode_core [runtime]
// ├── external: jcode_sys [runtime]
// ├── external: libc [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-app-core/src/server/runtime_commands.rs
// ├── crates/jcode-app-core/src/tool/mcp/dispatch.rs
// ├── crates/jcode-app-core/src/tool/mcp_inspect.rs
// ├── crates/jcode-app-core/src/tool/mcp_remote_management_tests.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── crates/jcode-base/src/mcp/oauth_login_race_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_01_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_03_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_04_tests.rs
// ├── crates/jcode-base/src/mcp/remote.rs
// └── crates/jcode-base/src/mcp/remote/connection.rs
//! OAuth 2.1 for remote MCP servers (MCP authorization spec 2025-06-18).
//!
//! Protected-resource metadata binds discovery to the requested MCP resource.
//! Servers that predate it (MCP 2025-03-26, for example Atlassian) fall back to
//! authorization-server metadata at the MCP origin, as the reference SDK does.
//! Validated RFC 8414 metadata (or OpenID discovery) supplies endpoints. Login
//! uses public dynamic registration or a configured public client ID, a
//! loopback callback, state and PKCE S256. Only explicit `login` opens a
//! browser. Background access merely reads or refreshes credentials, including
//! tokens rejected before expiry. Each configured server has its own
//! credentials, so servers sharing a URL can sign in to different accounts.
//!
//! All network requests refuse redirects. HTTPS is required, with a development
//! exception for loopback HTTP when the MCP resource itself is loopback. Remote
//! metadata cannot opt into that exception. Credentials live in an atomically
//! replaced owner-only file, without backups, with a separate cross-process lock.

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const STORE_FILE: &str = "mcp-oauth.json";
const STORE_VERSION: u32 = 1;
const EXPIRY_SKEW_SECS: i64 = 60;
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(15);
const STORE_LOCK_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_JSON_BYTES: usize = 1024 * 1024;
const MAX_CALLBACK_BYTES: usize = 16 * 1024;

/// One server's OAuth state. `Debug` deliberately does not expose credentials.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredOAuth {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    pub token_endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix seconds; `None` means the server did not report an expiry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// Discovered without protected-resource metadata (MCP 2025-03-26). Like
    /// the reference SDK, grants then omit the RFC 8707 `resource` parameter.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy_auth: bool,
}

/// Whose credentials to use. Configured servers get their own entry so servers
/// sharing a URL (one per Atlassian site or Slack workspace) keep separate
/// accounts. Entries saved under the bare URL before that remain readable.
/// Deliberately not `Debug`: the URL may carry a credential in its query.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    url: &'a str,
    server: Option<&'a str>,
}

impl<'a> Target<'a> {
    /// Credentials shared by every server with this URL.
    pub fn url(url: &'a str) -> Self {
        Self { url, server: None }
    }

    /// Credentials of one configured server, falling back to the shared URL
    /// entry written by older versions.
    pub fn server(server: &'a str, url: &'a str) -> Self {
        Self {
            url,
            server: Some(server),
        }
    }

    /// Storage keys in lookup order. Login writes only the first.
    fn keys(&self) -> Vec<String> {
        let resource = canonical_resource(self.url);
        match self.server {
            // Canonical URLs never contain '#', so this cannot collide with a
            // bare URL key.
            Some(server) => vec![format!("{resource}#server={server}"), resource],
            None => vec![resource],
        }
    }
}

impl std::fmt::Debug for StoredOAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredOAuth")
            .field("has_access_token", &self.access_token.is_some())
            .field("has_refresh_token", &self.refresh_token.is_some())
            .field("has_client_secret", &self.client_secret.is_some())
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// Secret-free state suitable for CLI/tool status output. No network requests.
#[derive(Debug, Clone, Default, Serialize)]
pub struct OAuthStatus {
    pub logged_in: bool,
    pub access_token_fresh: bool,
    pub can_refresh: bool,
    pub expires_at: Option<i64>,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    version: u32,
    #[serde(default)]
    servers: BTreeMap<String, StoredOAuth>,
    /// Logout tombstones prevent in-flight login/refresh from resurrecting tokens.
    #[serde(default)]
    generations: BTreeMap<String, u64>,
}

fn generation(store: &Store, key: &str) -> u64 {
    store.generations.get(key).copied().unwrap_or(0)
}

fn advance_generation(store: &mut Store, key: &str) -> Result<()> {
    let next = generation(store, key)
        .checked_add(1)
        .context("OAuth credential revision overflow")?;
    store.generations.insert(key.to_string(), next);
    Ok(())
}

mod resource;
use resource::{allow_loopback, checked_url, is_loopback};
pub use resource::{canonical_resource, validate_mcp_url};

fn store_path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join(STORE_FILE))
}

fn private_directory(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).context("could not create OAuth credential directory")?;
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        bail!("OAuth credential directory must be a real directory");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != jcode_sys::geteuid() {
            bail!("OAuth credential directory is not owned by the current user");
        }
    }
    jcode_core::fs::set_directory_permissions_owner_only(path)
        .context("could not secure OAuth credential directory")
}

fn secure_file(file: &File, _path: &Path) -> Result<()> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        bail!("OAuth credential path must be a regular file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.uid() != jcode_sys::geteuid() || metadata.nlink() != 1 {
            bail!("OAuth credential file must be owned by this user and not hard-linked");
        }
        // Repair legacy permissive files through the already-open descriptor.
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    jcode_core::fs::set_permissions_owner_only(_path)?;
    Ok(())
}

fn secret_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options
}

fn load_store_at(path: &Path) -> Result<Store> {
    // Windows has no O_NOFOLLOW. Reject obvious symlinks before opening there.
    #[cfg(not(unix))]
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        bail!("OAuth credential file must not be a symlink");
    }
    let mut file = match secret_options().read(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Store {
                version: STORE_VERSION,
                ..Default::default()
            });
        }
        Err(_) => bail!("could not open OAuth credential store"),
    };
    secure_file(&file, path)?;
    if file.metadata()?.len() > MAX_JSON_BYTES as u64 {
        bail!("OAuth credential store is too large");
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_JSON_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_JSON_BYTES {
        bail!("OAuth credential store is too large");
    }
    let store: Store = serde_json::from_slice(&bytes).map_err(|_| {
        anyhow::anyhow!("OAuth credential store is invalid; refusing to overwrite it")
    })?;
    if store.version != STORE_VERSION {
        bail!("unsupported OAuth credential store version");
    }
    Ok(store)
}

fn load_store() -> Result<Store> {
    load_store_at(&store_path()?)
}

fn save_store_at(path: &Path, store: &Store) -> Result<()> {
    let parent = path.parent().context("OAuth store has no directory")?;
    private_directory(parent)?;
    // The general storage writer keeps .bak copies. OAuth must not leave old
    // refresh tokens or logged-out credentials in such a backup.
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    jcode_core::fs::set_permissions_owner_only(temp.path())?;
    let bytes = serde_json::to_vec(store)?;
    if bytes.len() > MAX_JSON_BYTES {
        bail!("OAuth credential store is too large");
    }
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path)
        .map_err(|_| anyhow::anyhow!("could not replace OAuth credential store"))?;
    let backup = path.with_extension("bak");
    match std::fs::remove_file(backup) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(_) => bail!("could not remove legacy OAuth credential backup"),
    }
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

fn open_store_lock(path: &Path) -> Result<File> {
    open_lock_file(&path.with_extension("lock"))
}

fn open_lock_file(lock_path: &Path) -> Result<File> {
    private_directory(lock_path.parent().context("OAuth lock has no directory")?)?;
    #[cfg(not(unix))]
    if let Ok(meta) = std::fs::symlink_metadata(lock_path)
        && meta.file_type().is_symlink()
    {
        bail!("OAuth lock must not be a symlink");
    }
    let lock = secret_options()
        .read(true)
        .write(true)
        .create(true)
        .open(lock_path)
        .context("could not open OAuth credential lock")?;
    secure_file(&lock, lock_path)?;
    Ok(lock)
}

async fn lock_store(path: &Path) -> Result<File> {
    wait_lock(open_store_lock(path)?).await
}

async fn lock_refresh(path: &Path, resource: &str) -> Result<File> {
    let digest = URL_SAFE_NO_PAD.encode(Sha256::digest(resource.as_bytes()));
    let lock_path = path.with_file_name(format!("mcp-oauth-refresh-{digest}.lock"));
    wait_lock(open_lock_file(&lock_path)?).await
}

async fn wait_lock(file: File) -> Result<File> {
    tokio::time::timeout(STORE_LOCK_TIMEOUT, async {
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(()),
                Err(TryLockError::WouldBlock) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                Err(TryLockError::Error(_)) => bail!("could not lock OAuth credential store"),
            }
        }
    })
    .await
    .context("timed out locking OAuth credential store")??;
    // Dropping the handle releases the lock, including on future cancellation.
    Ok(file)
}

/// The first stored entry for `target`, with the key it was found under.
fn checked_entry(target: Target<'_>) -> Result<Option<(String, StoredOAuth)>> {
    validate_mcp_url(target.url)?;
    let mut store = load_store()?;
    Ok(target
        .keys()
        .into_iter()
        .find_map(|key| store.servers.remove(&key).map(|entry| (key, entry))))
}

fn checked_stored(target: Target<'_>) -> Result<Option<StoredOAuth>> {
    Ok(checked_entry(target)?.map(|(_, entry)| entry))
}

/// Compatibility accessor. Use `status` when a malformed/unreadable store must
/// be distinguished from being logged out. Never print this object's fields.
pub fn stored(url: &str) -> Option<StoredOAuth> {
    stored_for(Target::url(url))
}

/// `stored` for one configured server.
pub fn stored_for(target: Target<'_>) -> Option<StoredOAuth> {
    match checked_stored(target) {
        Ok(entry) => entry,
        Err(_) => {
            // Do not log URL or store contents, both may contain credentials.
            crate::logging::warn(
                "Cannot read stored MCP OAuth credentials; use OAuth status for details",
            );
            None
        }
    }
}

pub fn status(url: &str) -> Result<OAuthStatus> {
    status_for(Target::url(url))
}

pub fn status_for(target: Target<'_>) -> Result<OAuthStatus> {
    let Some(entry) = checked_stored(target)? else {
        return Ok(OAuthStatus::default());
    };
    Ok(OAuthStatus {
        logged_in: entry.access_token.is_some() || entry.refresh_token.is_some(),
        access_token_fresh: is_fresh(&entry),
        can_refresh: entry.refresh_token.is_some(),
        expires_at: entry.expires_at,
    })
}

/// Forget stored credentials. Local deletion does not revoke provider tokens.
/// A concurrent refresh/login causes a retryable error, never credential
/// resurrection or blocking a single-threaded async runtime on its own refresh.
pub fn logout(url: &str) -> Result<bool> {
    logout_for(Target::url(url))
}

/// A server logout also forgets the shared URL entry it would fall back to,
/// otherwise the server would silently keep using those credentials.
pub fn logout_for(target: Target<'_>) -> Result<bool> {
    validate_mcp_url(target.url)?;
    let path = store_path()?;
    let file = open_store_lock(&path)?;
    file.try_lock()
        .map_err(|_| anyhow::anyhow!("OAuth credential store is busy; retry logout"))?;
    let mut store = load_store_at(&path)?;
    let mut removed = false;
    for key in target.keys() {
        removed |= store.servers.remove(&key).is_some();
        advance_generation(&mut store, &key)?;
    }
    // Also removes a legacy backup even when the primary has no such entry.
    save_store_at(&path, &store)?;
    Ok(removed)
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

fn is_fresh(entry: &StoredOAuth) -> bool {
    entry
        .access_token
        .as_deref()
        .is_some_and(|token| !token.is_empty())
        && entry
            .expires_at
            .is_none_or(|exp| exp.saturating_sub(EXPIRY_SKEW_SECS) > now_secs())
}

#[path = "oauth_discovery.rs"]
mod discovery;
pub use discovery::AuthServerMetadata;
#[cfg(test)]
pub(crate) use discovery::www_authenticate_param;
use discovery::*;

mod token;
pub use token::{
    access_token, access_token_for, token_after_unauthorized, token_after_unauthorized_for,
};

mod login;
pub use login::{BrowserMode, LoginOptions, login, login_for};

#[cfg(test)]
use login::{callback_result, pkce_pair, registration_request};
#[cfg(test)]
use token::apply_token;

#[cfg(test)]
#[path = "oauth_tests.rs"]
mod tests;
