// Purpose: Record subscription denials, expiry times and observed login identity by provider and label.
// Invariants: Discard expired and replaced identities. Conditional clears preserve newer observations and unknown resets have a bounded lifetime. No file is touched under the ledger lock, no account store under the file lock, and no log line names an account.
// Outbound module/file tree:
// crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: hex [runtime]
// ├── external: serde [runtime]
// ├── external: sha2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/tests/account_exhaustion.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests/quota_recheck.rs
// └── crates/jcode-base/src/usage/recovery.rs
use super::*;

// ---------------------------------------------------------------------------
// Per-account exhaustion ledger
// ---------------------------------------------------------------------------

/// How long an account whose usage limit gave no reset time counts as
/// exhausted.
pub(crate) const UNKNOWN_RESET_EXHAUSTION_SECS: i64 = 30 * 60;

#[derive(Clone, Debug)]
struct AccountExhaustion {
    /// OpenAI observation version, assigned under the ledger lock.
    generation: u64,
    /// Reset time reported by the provider.
    resets_at: Option<i64>,
    /// When it was recorded (used when `resets_at` is unknown).
    recorded_at: i64,
    observed_at: std::time::Instant,
    /// Credential fingerprint of the login that ran out (see
    /// [`account_fingerprint`]). A different login later stored under the
    /// same label (relogin, relabel) is another subscription and must not
    /// inherit this mark.
    fingerprint: Option<String>,
    /// See [`SavedExhaustion::login`].
    login: Option<String>,
}

impl AccountExhaustion {
    fn until(&self) -> i64 {
        mark_until(self.resets_at, self.recorded_at)
    }
}

fn mark_until(resets_at: Option<i64>, recorded_at: i64) -> i64 {
    resets_at.unwrap_or(recorded_at.saturating_add(UNKNOWN_RESET_EXHAUSTION_SECS))
}

/// How far a clock may be set back before a mark counts as from the future.
const CLOCK_CORRECTION_SECS: i64 = 60;

/// Without a reset time only the clock tells how old a mark is. One from the
/// future means the clock was set back, so its age is unknown.
fn is_over(resets_at: Option<i64>, recorded_at: i64) -> bool {
    let now = now_unix();
    let from_the_future = recorded_at > now.saturating_add(CLOCK_CORRECTION_SECS);
    mark_until(resets_at, recorded_at) <= now || (resets_at.is_none() && from_the_future)
}

type AccountKey = (AccountProviderKind, String);

/// Process-wide: exhaustion is a fact about the account (every window on it
/// is out), unlike the pin, which is per session.
static ACCOUNT_EXHAUSTION: LazyLock<Mutex<HashMap<AccountKey, AccountExhaustion>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Every request asks the ledger, so never hold it across file access.
fn ledger() -> std::sync::MutexGuard<'static, HashMap<AccountKey, AccountExhaustion>> {
    ACCOUNT_EXHAUSTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A mark on disk, for the next daemon: without it a restarted session goes home
/// to an account that is still out of usage and fails over again.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct SavedExhaustion {
    kind: AccountProviderKind,
    label: String,
    resets_at: Option<i64>,
    recorded_at: i64,
    /// Hash of the login that ran out. Another one found there later is not marked.
    login: Option<String>,
}

impl SavedExhaustion {
    fn new((kind, label): &AccountKey, entry: &AccountExhaustion) -> Self {
        Self {
            kind: *kind,
            label: label.clone(),
            resets_at: entry.resets_at,
            recorded_at: entry.recorded_at,
            login: entry.login.clone(),
        }
    }

    fn is_for(&self, (kind, label): &AccountKey) -> bool {
        self.kind == *kind && self.label == *label
    }
}

fn saved_exhaustion_path() -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("account_exhaustion.json"))
}

/// The saved marks, and whether the file itself was sound. A damaged one gives
/// the marks of its backup, or none.
fn load_saved_exhaustion(path: &std::path::Path) -> (Vec<SavedExhaustion>, bool) {
    let mut sound = true;
    let read = crate::storage::read_json_with_recovery_handler(path, |_| sound = false);
    let reason = match read {
        Ok(saved) if sound => return (saved, true),
        Ok(saved) => {
            crate::logging::warn("The usage-limit marks were damaged, using their backup");
            return (saved, false);
        }
        // A JSON error quotes what it found, which can be an account name.
        Err(error) => match error.downcast_ref::<std::io::Error>() {
            Some(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (Vec::new(), true);
            }
            Some(error) => error.kind().to_string(),
            None => "damaged file".to_string(),
        },
    };
    crate::logging::warn(&format!("Could not read the usage-limit marks: {reason}"));
    (Vec::new(), false)
}

/// Change the saved marks while no other thread or process does. The caller may
/// hold an account store lock, so `change` must not wait for one.
fn update_saved_exhaustion(change: impl FnOnce(&mut Vec<SavedExhaustion>)) -> anyhow::Result<()> {
    let path = saved_exhaustion_path()?;
    if let Some(home) = path.parent() {
        crate::storage::ensure_dir(home)?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    // Closing the file releases it.
    lock.lock()?;
    let (before, sound) = load_saved_exhaustion(&path);
    let mut saved = before.clone();
    if !sound {
        // The backup is one version old, so add what this process knows.
        for (key, entry) in ledger().iter() {
            saved.retain(|mark| !mark.is_for(key));
            saved.push(SavedExhaustion::new(key, entry));
        }
    }
    change(&mut saved);
    if !sound || saved != before {
        crate::storage::write_json_secret(&path, &saved)?;
    }
    Ok(())
}

/// Labels of the stored accounts by kind. A kind is left out when its store or
/// the config cannot be read, which says nothing about removed accounts.
fn stored_labels() -> Vec<(AccountProviderKind, Vec<String>)> {
    let mut stored = Vec::new();
    if let Ok(accounts) = crate::auth::codex::list_accounts() {
        let labels = accounts.into_iter().map(|account| account.label);
        stored.push((AccountProviderKind::OpenAi, labels.collect()));
    }
    if let Ok(accounts) = crate::auth::claude::list_accounts() {
        let labels: Vec<_> = accounts.into_iter().map(|account| account.label).collect();
        // Not `claude_code::instance_ids`: that one also leaves accounts out
        // while the `claude` binary is missing or the config is broken.
        if let Ok(config) = crate::config::Config::load_strict() {
            let mut settings = config.provider.claude_code;
            settings.jcode_accounts.clone_from(&labels);
            let instances = settings.effective_instances().into_iter();
            let ids = instances.map(|instance| instance.id).collect();
            stored.push((AccountProviderKind::ClaudeCode, ids));
        }
        stored.push((AccountProviderKind::Claude, labels));
    }
    stored
}

/// Drop marks that are over and marks of removed accounts.
fn prune_saved(saved: &mut Vec<SavedExhaustion>, stored: &[(AccountProviderKind, Vec<String>)]) {
    saved.retain(|mark| {
        let removed = stored
            .iter()
            .any(|(kind, labels)| *kind == mark.kind && !labels.contains(&mark.label));
        !removed && !is_over(mark.resets_at, mark.recorded_at)
    });
}

/// Unlike the live ledger, which reads no CLI profile on the request path, a
/// saved mark also knows the login of a Claude Code instance.
fn login_hash(kind: AccountProviderKind, label: &str) -> Option<String> {
    use sha2::Digest;
    let login = if kind == AccountProviderKind::ClaudeCode {
        let instance = crate::auth::claude_code::instance(label)?;
        crate::auth::claude_code::instance_identity(&instance)?.email?
    } else {
        account_fingerprint(kind, label)?
    };
    Some(hex::encode(sha2::Sha256::digest(login)))
}

/// Bring the saved mark of one account in line with the ledger. It reads the
/// ledger under the file lock, so the last of several saves writes the latest
/// state. Call it with the ledger unlocked.
fn save_exhaustion(key: &AccountKey, stored: &[(AccountProviderKind, Vec<String>)]) {
    let result = crate::util::run_blocking_io(|| {
        update_saved_exhaustion(|saved| {
            saved.retain(|mark| !mark.is_for(key));
            let current = ledger()
                .get(key)
                .map(|entry| SavedExhaustion::new(key, entry));
            saved.extend(current);
            prune_saved(saved, stored);
        })
    });
    if let Err(error) = result {
        crate::logging::warn(&format!("Could not save a usage-limit mark: {error:#}"));
    }
}

/// Take over the marks an earlier process saved, unless their reset passed,
/// their account is gone or another login holds the label now. Marks of this
/// process win.
pub(crate) fn restore_saved_exhaustion() {
    let Ok(path) = saved_exhaustion_path() else {
        return;
    };
    if !path.exists() {
        return;
    }
    let stored = stored_labels();
    let mut marks = Vec::new();
    let result = crate::util::run_blocking_io(|| {
        // Older versions left them readable to others.
        crate::storage::harden_secret_file_permissions(&path);
        crate::storage::harden_secret_file_permissions(&path.with_extension("bak"));
        update_saved_exhaustion(|saved| {
            prune_saved(saved, &stored);
            marks.clone_from(saved);
        })
    });
    if let Err(error) = result {
        crate::logging::warn(&format!(
            "Could not update the saved usage-limit marks: {error:#}"
        ));
    }
    for mark in marks {
        if login_hash(mark.kind, &mark.label) != mark.login {
            continue;
        }
        let entry = AccountExhaustion {
            // Older than every OpenAI snapshot this process takes.
            generation: 0,
            resets_at: mark.resets_at,
            recorded_at: mark.recorded_at,
            observed_at: std::time::Instant::now(),
            fingerprint: account_fingerprint(mark.kind, &mark.label),
            login: mark.login,
        };
        ledger().entry((mark.kind, mark.label)).or_insert(entry);
    }
}

pub(super) fn now_unix() -> i64 {
    let now = chrono::Utc::now().timestamp();
    #[cfg(test)]
    let now = now + CLOCK_AHEAD.get();
    now
}

#[cfg(test)]
thread_local! {
    /// Seconds the ledger's clock runs ahead on this thread, so that a test
    /// can pass a reset without waiting for it.
    pub(crate) static CLOCK_AHEAD: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// Fingerprint of the login currently stored at `label`: the account
/// identity (email, else provider account id, else a refresh-token hash).
/// Usage limits belong to the subscription, so a token refresh keeps the
/// fingerprint while a login to another subscription changes it.
fn account_fingerprint(kind: AccountProviderKind, label: &str) -> Option<String> {
    match kind {
        AccountProviderKind::Claude => crate::auth::claude::list_accounts()
            .ok()?
            .iter()
            .find(|account| account.label == label)
            .and_then(crate::auth::claude::account_identity),
        AccountProviderKind::OpenAi => crate::auth::codex::list_accounts()
            .ok()?
            .iter()
            .find(|account| account.label == label)
            .and_then(crate::auth::codex::account_identity),
        AccountProviderKind::ClaudeCode => None,
    }
}

pub(crate) fn record_account_exhausted(
    kind: AccountProviderKind,
    label: &str,
    resets_at: Option<i64>,
) {
    let fingerprint = account_fingerprint(kind, label);
    let login = login_hash(kind, label);
    if kind == AccountProviderKind::ClaudeCode {
        crate::usage::record_usage_denial(&format!("claude-code::{label}"));
    }
    let now = now_unix();
    // A reset time that already passed (the account is limited again after
    // its reset, clock skew, a stale header) says nothing about when it
    // resets now. Treat it as unknown, or the mark would clear at once and
    // the next turn would resend the doomed request or bounce back to it.
    let resets_at = resets_at.filter(|at| *at > now);
    let key = (kind, label.to_string());
    let mut ledger = ledger();
    let generation = if kind == AccountProviderKind::OpenAi {
        crate::usage::note_openai_unavailability_observed()
    } else {
        0
    };
    let entry = AccountExhaustion {
        generation,
        resets_at,
        recorded_at: now,
        observed_at: std::time::Instant::now(),
        fingerprint,
        login,
    };
    ledger.insert(key.clone(), entry);
    drop(ledger);
    save_exhaustion(&key, &stored_labels());
}

/// Compare and remove under one lock, then save. A caller may hold an account
/// store lock, so this looks for no removed accounts.
fn clear_if(key: &AccountKey, is_old: impl FnOnce(&AccountExhaustion) -> bool) {
    let mut ledger = ledger();
    if ledger.get(key).is_some_and(is_old) {
        ledger.remove(key);
        drop(ledger);
        save_exhaustion(key, &[]);
    }
}

pub(in crate::provider) fn clear_openai_account_exhausted_through_generation(
    label: &str,
    generation: u64,
) {
    let key = (AccountProviderKind::OpenAi, label.to_string());
    clear_if(&key, |entry| entry.generation <= generation);
}

pub(crate) fn clear_account_exhausted(kind: AccountProviderKind, label: &str) {
    let key = (kind, label.to_string());
    let known = ledger().remove(&key).is_some();
    // Another process may have saved a mark this one does not know.
    if known || saved_exhaustion_path().is_ok_and(|path| path.exists()) {
        save_exhaustion(&key, &[]);
    }
}

pub(crate) fn clear_account_exhausted_before(
    kind: AccountProviderKind,
    label: &str,
    probe_started: std::time::Instant,
) {
    let key = (kind, label.to_string());
    clear_if(&key, |entry| entry.observed_at <= probe_started);
}

/// Live ledger entry for `label`: dropped once its reset passed, or when the
/// login stored at `label` is no longer the one that ran out.
fn live_exhaustion(kind: AccountProviderKind, label: &str) -> Option<AccountExhaustion> {
    let fingerprint = account_fingerprint(kind, label);
    let mut ledger = ledger();
    let key = (kind, label.to_string());
    let entry = ledger.get(&key)?.clone();
    // Strict comparison. An email/account-id fingerprint is stable across
    // token refreshes. A weak refresh-hash one rotates on refresh, which only
    // drops the mark early (one request re-learns it); inheriting a mark
    // would block a fresh subscription until the old one's reset.
    if is_over(entry.resets_at, entry.recorded_at) || entry.fingerprint != fingerprint {
        ledger.remove(&key);
        return None;
    }
    Some(entry)
}

/// `Some(until)` while `label` is known to be out of usage (unix seconds of
/// the reset, or of the end of the unknown-reset window). `None` once reset,
/// or once another login took over the label.
pub(crate) fn account_exhausted(kind: AccountProviderKind, label: &str) -> Option<i64> {
    live_exhaustion(kind, label).map(|entry| entry.until())
}

/// Reported reset time of `label`, if recorded and still in the future.
pub(crate) fn account_resets_at(kind: AccountProviderKind, label: &str) -> Option<i64> {
    live_exhaustion(kind, label).and_then(|entry| entry.resets_at)
}

/// Forgets the marks as a stopped process does: the saved ones stay.
#[cfg(test)]
pub(crate) fn reset_account_exhaustion_for_tests() {
    ledger().clear();
}

/// Local wall-clock `HH:MM` for a unix time.
pub(crate) fn format_reset_clock(unix: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(unix, 0)
        .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_else(|| "?".to_string())
}

/// Compact "1h12m" / "5m" style duration.
pub(crate) fn format_reset_in(secs: i64) -> String {
    let secs = secs.max(0);
    let days = secs / 86_400;
    let hours = secs % 86_400 / 3_600;
    let minutes = secs % 3_600 / 60;
    if days > 0 {
        format!("{days}d{hours}h")
    } else if hours > 0 {
        format!("{hours}h{minutes:02}m")
    } else {
        format!("{}m", minutes.max(1))
    }
}
