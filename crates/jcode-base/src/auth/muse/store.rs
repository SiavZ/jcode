// Purpose: Lock, validate, save and clear Muse credentials and refresh stale usage snapshots.
// Invariants: Compare the stored account under lock after minting so logout or another login cannot be overwritten.
// Outbound module/file tree:
// crates/jcode-base/src/auth/muse/store.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/muse/device.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/muse/store.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/muse_tests.rs
// └── crates/jcode-base/src/auth/muse_tests/refresh.rs
use super::*;

use std::path::{Path, PathBuf};

/// Jcode-owned credential file path. The file lives under `JCODE_HOME` and is
/// never a Muse-owned file.
pub fn credentials_path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join(CREDENTIALS_FILE_NAME))
}

/// Sibling lock file path used for cross-process advisory synchronization.
pub fn credentials_lock_path() -> Result<PathBuf> {
    Ok(credentials_path()?.with_extension("lock"))
}

/// Process-wide lock synchronizing credential modifications and read-compare-write cycles.
static CREDENTIALS_MUTEX: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();

fn credentials_mutex() -> &'static std::sync::Mutex<()> {
    CREDENTIALS_MUTEX.get_or_init(|| std::sync::Mutex::new(()))
}

/// Test-only hook invoked inside [`refresh_credentials`]' locked critical
/// section, after the final reload/compare and before the credential write.
///
/// It exists so a test can prove that a concurrent logout cannot interleave
/// between the comparison and the write. Bound to `Send` rather than
/// `Send + Sync` because the hook holds a channel receiver.
#[cfg(test)]
static REFRESH_CRITICAL_SECTION_HOOK: std::sync::Mutex<Option<Box<dyn Fn() + Send>>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
pub(crate) struct RefreshCriticalSectionHookGuard;

#[cfg(test)]
impl Drop for RefreshCriticalSectionHookGuard {
    fn drop(&mut self) {
        *REFRESH_CRITICAL_SECTION_HOOK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

#[cfg(test)]
pub(crate) fn set_refresh_critical_section_hook<F>(hook: F) -> RefreshCriticalSectionHookGuard
where
    F: Fn() + Send + 'static,
{
    *REFRESH_CRITICAL_SECTION_HOOK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Box::new(hook));
    RefreshCriticalSectionHookGuard
}

#[cfg(test)]
fn run_refresh_critical_section_hook() {
    // Take the hook so it runs at most once, and so the slot mutex is not held
    // while the hook body runs: a panicking hook must not poison the slot.
    let hook = REFRESH_CRITICAL_SECTION_HOOK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    if let Some(hook) = hook {
        hook();
    }
}

/// Cross-process advisory lock on the credentials lock file.
///
/// Uses the standard library's portable `File::lock`, so the guarantee holds on
/// Windows as well as Unix. The same idiom already guards pending scriptable
/// logins, and it avoids a platform-specific downgrade that would leave the
/// refresh-versus-logout race open on non-Unix hosts.
#[derive(Debug)]
pub(crate) struct FileLockGuard {
    file: std::fs::File,
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        // Releasing explicitly the lock, then dropping the handle. `lock()` is
        // blocking and retries on interruption, so no manual retry loop is
        // needed here.
        let _ = self.file.unlock();
    }
}

fn acquire_file_lock(lock_path: &Path) -> Result<FileLockGuard> {
    if let Some(parent) = lock_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(lock_path)
        .with_context(|| format!("Failed to open lock file {}", lock_path.display()))?;
    crate::storage::harden_secret_file_permissions(lock_path);
    file.lock()
        .with_context(|| format!("Failed to acquire lock on {}", lock_path.display()))?;
    Ok(FileLockGuard { file })
}

/// Advisory lock guard protecting credential read-compare-write, save, and clear
/// operations against concurrent threads in the same process and against other
/// processes, on every supported platform.
pub(crate) struct CredentialsLockGuard {
    _file_guard: FileLockGuard,
    _process_guard: std::sync::MutexGuard<'static, ()>,
}

pub(crate) fn lock_credentials() -> Result<CredentialsLockGuard> {
    let process_guard = credentials_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let lock_path = credentials_lock_path()?;
    let file_guard = acquire_file_lock(&lock_path)?;
    Ok(CredentialsLockGuard {
        _file_guard: file_guard,
        _process_guard: process_guard,
    })
}

/// Persist credentials to Jcode's own file with owner-only permissions. The
/// subscription gates are re-checked fail-closed so a key can never be stored
/// for an inactive subscription, a payment requirement, or an unexpected API
/// base URL.
pub fn save_credentials(credentials: &MuseCredentials) -> Result<()> {
    let _guard = lock_credentials()?;
    save_credentials_locked(credentials)
}

/// Internal helper that persists credentials assuming [`lock_credentials`] is
/// already held by the caller.
fn save_credentials_locked(credentials: &MuseCredentials) -> Result<()> {
    ensure_enabled()?;
    validate_stored_credentials(credentials)
        .map_err(|err| anyhow::anyhow!("Refusing to store Muse credentials: {err:#}"))?;
    let path = credentials_path()?;
    let json = serde_json::to_string_pretty(credentials).context("Failed to encode credentials")?;
    crate::storage::write_text_secret(&path, &json)
        .with_context(|| format!("Failed to write {}", path.display()))?;
    crate::auth::AuthStatus::invalidate_cache();
    Ok(())
}

/// Load stored credentials. Returns an error when none are stored or the
/// stored record fails fail-closed validation (key, access token, base URL,
/// active flag). Validation errors redact all secret material.
pub fn load_credentials() -> Result<MuseCredentials> {
    let path = credentials_path()?;
    if !path.exists() {
        anyhow::bail!("Muse subscription login not found");
    }
    crate::storage::harden_secret_file_permissions(&path);
    // Drop serde's value-specific error detail so a tampered file's values
    // cannot echo into error chains; the path context is safe.
    let credentials: MuseCredentials = crate::storage::read_json(&path)
        .map_err(|_| anyhow::anyhow!("Stored Muse credentials are not valid JSON/expected shape"))
        .with_context(|| format!("Failed to read {}", path.display()))?;
    validate_stored_credentials(&credentials)?;
    Ok(credentials)
}

/// Fail-closed validation shared by [`load_credentials`] and
/// [`save_credentials`].
pub(super) fn validate_stored_credentials(credentials: &MuseCredentials) -> Result<()> {
    for (label, value) in [
        ("api key", credentials.api_key.as_str()),
        ("access token", credentials.access_token.as_str()),
    ] {
        if value.trim().is_empty() {
            anyhow::bail!("Stored Muse credentials carry an empty {label}");
        }
        if value.bytes().any(|byte| byte == b'\r' || byte == b'\n') {
            anyhow::bail!("Stored Muse credentials carry a malformed {label}");
        }
    }
    if credentials.base_url != EXPECTED_API_BASE_URL {
        anyhow::bail!("Stored Muse credentials carry an unexpected base URL");
    }
    if !credentials.is_subs_active {
        anyhow::bail!("Stored Muse subscription is not active");
    }
    Ok(())
}

/// True when a non-empty stored key exists.
pub fn has_cached_auth() -> bool {
    load_credentials()
        .map(|credentials| !credentials.api_key.trim().is_empty())
        .unwrap_or(false)
}

/// Delete the stored credentials. Missing file is success.
pub fn clear_credentials() -> Result<()> {
    let _guard = lock_credentials()?;
    clear_credentials_locked()
}

/// Internal helper that deletes credentials assuming [`lock_credentials`] is
/// already held by the caller.
fn clear_credentials_locked() -> Result<()> {
    let path = credentials_path()?;
    if path.exists() {
        std::fs::remove_file(&path)
            .with_context(|| format!("Failed to remove {}", path.display()))?;
        crate::auth::AuthStatus::invalidate_cache();
    }
    Ok(())
}

/// Re-mint the subscription key from the stored OAuth access token and persist
/// the result. Fails closed (no pay-as-you-go fallback) when the login was
/// revoked or the subscription is no longer active.
///
/// To avoid resurrecting a logged-out session, the stored file is reloaded
/// after the network call and the save is skipped (returning an error) when
/// the stored access token changed or disappeared mid-mint.
pub async fn refresh_credentials(client: &reqwest::Client) -> Result<MuseCredentials> {
    ensure_enabled()?;
    let stored = load_credentials()?;
    let credentials = mint_credentials(client, &stored.access_token).await?;
    let _guard = lock_credentials()?;
    let current = load_credentials();
    match current {
        Ok(current) if current.access_token == stored.access_token => {}
        _ => anyhow::bail!("Muse credentials changed during refresh; refusing to overwrite"),
    }
    #[cfg(test)]
    run_refresh_critical_section_hook();
    save_credentials_locked(&credentials)?;
    Ok(credentials)
}

/// Return stored credentials, re-minting only when the client-side daily
/// checkpoint has passed (observed client policy, not server expiry). Revoked
/// logins fail closed; they never fall back to another billing route.
pub async fn refresh_if_needed(client: &reqwest::Client) -> Result<MuseCredentials> {
    ensure_enabled()?;
    let stored = load_credentials()?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let age_ms = now_ms.saturating_sub(stored.minted_at_ms);
    if stored.minted_at_ms > 0 && age_ms < MINT_TTL_MS.saturating_sub(REFRESH_SAFETY_WINDOW_MS) {
        return Ok(stored);
    }
    refresh_credentials(client).await
}

/// Human-readable usage based on the stored mint snapshot. Labeled as a
/// snapshot, never implied to be live or per-turn data.
///
/// Only finite 0..=100 percentages and 1..=10080-minute durations are
/// rendered (values outside are dropped, never clamped or fabricated). When
/// no valid window/weekly percent survives, the summary reports
/// `quota unknown` even if a tier string exists, because tier alone says
/// nothing about remaining quota.
pub fn usage_summary() -> Option<String> {
    let credentials = load_credentials().ok()?;
    let mut parts = Vec::new();
    if let Some(usage) = credentials.subs_usage.as_ref() {
        if let Some(percent) = valid_percent(usage.window_used_percent) {
            let window = usage
                .window_duration_mins
                .filter(|mins| (1..=10_080).contains(mins))
                .map(|mins| format!("{mins}-minute"))
                .unwrap_or_else(|| "current".to_string());
            parts.push(format!("{window} window {percent:.0}% used"));
        }
        if let Some(percent) = valid_percent(usage.weekly_used_percent) {
            parts.push(format!("weekly {percent:.0}% used"));
        }
        if !parts.is_empty()
            && let Some(tier) = usage
                .tier
                .as_deref()
                .map(sanitize_tier)
                .filter(|tier| !tier.is_empty())
        {
            parts.push(format!("tier {tier}"));
        }
    }
    let detail = if parts.is_empty() {
        "quota unknown".to_string()
    } else {
        parts.join("; ")
    };
    Some(format!(
        "Muse subscription usage (last account snapshot, not live): {detail}"
    ))
}

/// Accept only finite 0..=100 percentages; reject NaN, infinities, and
/// out-of-range values instead of rendering them.
fn valid_percent(value: Option<f64>) -> Option<f64> {
    value.filter(|percent| percent.is_finite() && (0.0..=100.0).contains(percent))
}

/// Strip control characters from a tier label and cap its length so a
/// hostile snapshot cannot inject terminal escape sequences or junk.
fn sanitize_tier(tier: &str) -> String {
    tier.chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(64)
        .collect()
}
