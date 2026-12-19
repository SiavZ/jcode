// Purpose: Record subscription denials, expiry times and observed login identity by provider and label.
// Invariants: Discard expired and replaced identities. Conditional clears preserve newer observations and unknown resets have a bounded lifetime.
// Outbound module/file tree:
// crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [runtime]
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
}

impl AccountExhaustion {
    fn until(&self) -> i64 {
        self.resets_at
            .unwrap_or(self.recorded_at + UNKNOWN_RESET_EXHAUSTION_SECS)
    }
}

/// Process-wide: exhaustion is a fact about the account (every window on it
/// is out), unlike the pin, which is per session.
static ACCOUNT_EXHAUSTION: LazyLock<
    Mutex<HashMap<(AccountProviderKind, String), AccountExhaustion>>,
> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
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
    if kind == AccountProviderKind::ClaudeCode {
        crate::usage::record_usage_denial(&format!("claude-code::{label}"));
    }
    let now = now_unix();
    // A reset time that already passed (the account is limited again after
    // its reset, clock skew, a stale header) says nothing about when it
    // resets now. Treat it as unknown, or the mark would clear at once and
    // the next turn would resend the doomed request or bounce back to it.
    let resets_at = resets_at.filter(|at| *at > now);
    let mut ledger = ACCOUNT_EXHAUSTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let generation = if kind == AccountProviderKind::OpenAi {
        crate::usage::note_openai_unavailability_observed()
    } else {
        0
    };
    ledger.insert(
        (kind, label.to_string()),
        AccountExhaustion {
            generation,
            resets_at,
            recorded_at: now,
            observed_at: std::time::Instant::now(),
            fingerprint,
        },
    );
}

pub(in crate::provider) fn clear_openai_account_exhausted_through_generation(
    label: &str,
    generation: u64,
) {
    let mut ledger = ACCOUNT_EXHAUSTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (AccountProviderKind::OpenAi, label.to_string());
    if ledger
        .get(&key)
        .is_some_and(|entry| entry.generation <= generation)
    {
        ledger.remove(&key);
    }
}

pub(crate) fn clear_account_exhausted(kind: AccountProviderKind, label: &str) {
    ACCOUNT_EXHAUSTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&(kind, label.to_string()));
}

pub(crate) fn clear_account_exhausted_before(
    kind: AccountProviderKind,
    label: &str,
    probe_started: std::time::Instant,
) {
    let mut ledger = ACCOUNT_EXHAUSTION.lock().unwrap_or_else(|p| p.into_inner());
    let key = (kind, label.to_string());
    if ledger
        .get(&key)
        .is_some_and(|entry| entry.observed_at <= probe_started)
    {
        ledger.remove(&key);
    }
}

/// Live ledger entry for `label`: dropped once its reset passed, or when the
/// login stored at `label` is no longer the one that ran out.
fn live_exhaustion(kind: AccountProviderKind, label: &str) -> Option<AccountExhaustion> {
    let fingerprint = account_fingerprint(kind, label);
    let mut ledger = ACCOUNT_EXHAUSTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (kind, label.to_string());
    let entry = ledger.get(&key)?.clone();
    // Strict comparison. An email/account-id fingerprint is stable across
    // token refreshes. A weak refresh-hash one rotates on refresh, which only
    // drops the mark early (one request re-learns it); inheriting a mark
    // would block a fresh subscription until the old one's reset.
    if entry.until() <= now_unix() || entry.fingerprint != fingerprint {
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

#[cfg(test)]
pub(crate) fn reset_account_exhaustion_for_tests() {
    ACCOUNT_EXHAUSTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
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
