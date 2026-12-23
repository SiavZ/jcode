// Purpose: Record refresh outcomes, report credential state and suppress retries for rejected grants.
// Invariants: Store token fingerprints, bound error text and merge rejection history under the home store lock.
// Outbound module/file tree:
// crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-auth-types/src/lib.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/refresh_state/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-app-core/src/server/turn_failover_instance_tests.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/cursor/direct.rs
// ├── crates/jcode-base/src/auth/doctor.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/google/refresh.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth/claude_records.rs
// ├── crates/jcode-base/src/auth/oauth/openai_tokens.rs
// ├── crates/jcode-base/src/auth/oauth_source_refresh.rs
// ├── crates/jcode-base/src/auth/oauth_tests/openai_refresh_deadline.rs
// ├── crates/jcode-base/src/auth/openai_refresh_pin.rs
// ├── crates/jcode-base/src/auth/provider_keys_1_tests.rs
// ├── crates/jcode-base/src/auth/refresh_state/tests.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/tests/pool_targets.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/disk_cache.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/commands_auto_poke_errors.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// └── src/cli/commands/report_info/auth_status.rs
use anyhow::Result;
use std::collections::BTreeMap;
use std::path::PathBuf;

const REFRESH_STATUS_FILE: &str = "auth-refresh-state.json";
const MAX_ERROR_CHARS: usize = 240;

pub use jcode_auth_types::ProviderRefreshRecord;

/// Lifecycle of one provider credential, as observed from refresh outcomes.
///
/// This is the single source of truth for "can we use / should we retry this
/// credential", replacing the per-provider ad-hoc checks that let a permanently
/// dead OpenAI refresh token get re-attempted every 15 minutes for two days
/// while the equivalent Claude token was correctly suppressed.
///
/// The important property is that [`CredState::Rejected`] is **terminal for a
/// given token fingerprint**: nothing but minting a new token clears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredState {
    /// No credential recorded for this provider at all.
    Absent,
    /// A credential exists but has never been observed working.
    Present,
    /// A refresh succeeded at some point and nothing has failed since.
    Verified,
    /// A refresh failed transiently. Still worth retrying.
    Stale,
    /// The provider permanently rejected this credential. Terminal: no
    /// background sweep, catalog refresh, or per-turn retry may attempt it.
    Rejected,
}

impl CredState {
    /// Stable label for logs, telemetry, and UI. Closed vocabulary: these
    /// strings are safe to send verbatim in telemetry.
    pub fn label(self) -> &'static str {
        match self {
            CredState::Absent => "absent",
            CredState::Present => "present",
            CredState::Verified => "verified",
            CredState::Stale => "stale",
            CredState::Rejected => "rejected",
        }
    }

    /// Human-facing status line used by onboarding and `/login` surfaces.
    ///
    /// Deriving every label from one function is what makes it impossible to
    /// show "login expired" for a provider that was never configured.
    pub fn user_facing_label(self) -> &'static str {
        match self {
            CredState::Absent => "not configured",
            CredState::Present => "configured, not yet verified",
            CredState::Verified => "ready",
            CredState::Stale => "needs a retry",
            CredState::Rejected => "login expired, sign in again",
        }
    }

    /// Whether a refresh attempt against this credential can possibly succeed.
    pub fn is_retryable(self) -> bool {
        !matches!(self, CredState::Rejected)
    }

    /// Whether the credential is currently believed usable without user action.
    pub fn is_usable(self) -> bool {
        matches!(
            self,
            CredState::Present | CredState::Verified | CredState::Stale
        )
    }
}

/// Classify a provider's credential from its recorded refresh history.
///
/// `refresh_token` is optional because some providers (API keys) have nothing
/// to fingerprint; without it we cannot distinguish "this exact token was
/// rejected" from "some older token was", so we conservatively report
/// [`CredState::Stale`] and allow a retry.
pub fn cred_state(provider_id: &str, refresh_token: Option<&str>) -> CredState {
    let Some(record) = get(provider_id) else {
        return CredState::Absent;
    };
    if let Some(token) = refresh_token
        && refresh_token_is_known_rejected(provider_id, token)
    {
        return CredState::Rejected;
    }
    match (
        record.last_error.is_some(),
        record.last_success_ms.is_some(),
    ) {
        (true, _) => CredState::Stale,
        (false, true) => CredState::Verified,
        (false, false) => CredState::Present,
    }
}

/// Guard to call before spending a network round-trip on a token refresh.
///
/// Returns an error describing the permanent rejection when the exact token was
/// already rejected, so callers can fall through to their own fallback (API key,
/// another provider) instead of retrying something that cannot recover.
pub fn ensure_refresh_allowed(
    provider_id: &str,
    refresh_token: &str,
    relogin_hint: &str,
) -> Result<()> {
    if refresh_token_is_known_rejected(provider_id, refresh_token) {
        anyhow::bail!(
            "{provider_id} refresh token was previously rejected by the provider and cannot be refreshed. {relogin_hint}"
        );
    }
    Ok(())
}

/// Record the outcome of a refresh attempt, routing permanent rejections into
/// the terminal state and everything else into the retryable one.
///
/// Every provider must funnel failures through here rather than calling
/// [`record_failure`] directly, otherwise it silently opts out of the
/// terminal-rejection guarantee.
pub fn record_refresh_outcome<T>(provider_id: &str, refresh_token: &str, result: &Result<T>) {
    match result {
        Ok(_) => {
            let _ = record_success(provider_id);
        }
        Err(err) => {
            let message = err.to_string();
            if error_is_permanent_rejection(&message) {
                let _ = record_permanent_rejection(provider_id, refresh_token, &message);
            } else {
                let _ = record_failure(provider_id, &message);
            }
        }
    }
}

pub fn status_path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join(REFRESH_STATUS_FILE))
}

pub fn load_all() -> BTreeMap<String, ProviderRefreshRecord> {
    let Ok(path) = status_path() else {
        return BTreeMap::new();
    };
    crate::storage::read_json(&path).unwrap_or_default()
}

pub fn get(provider_id: &str) -> Option<ProviderRefreshRecord> {
    load_all().get(provider_id).cloned()
}

pub fn record_success(provider_id: &str) -> Result<()> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    upsert(
        provider_id,
        ProviderRefreshRecord {
            last_attempt_ms: now_ms,
            last_success_ms: Some(now_ms),
            last_error: None,
            rejected_refresh_fingerprint: None,
            rejected_refresh_fingerprints: Vec::new(),
        },
    )
}

pub fn record_failure(provider_id: &str, error: impl AsRef<str>) -> Result<()> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut message = error.as_ref().trim().to_string();
    if message.chars().count() > MAX_ERROR_CHARS {
        message = message.chars().take(MAX_ERROR_CHARS).collect::<String>();
        message.push('…');
    }
    let mut record = get(provider_id).unwrap_or(ProviderRefreshRecord {
        last_attempt_ms: now_ms,
        last_success_ms: None,
        last_error: None,
        rejected_refresh_fingerprint: None,
        rejected_refresh_fingerprints: Vec::new(),
    });
    record.last_attempt_ms = now_ms;
    record.last_error = Some(message);
    upsert(provider_id, record)
}

/// Stable, non-reversible fingerprint of a refresh token.
///
/// Only the fingerprint is persisted, never the token itself, so a leaked
/// refresh-state file cannot be replayed against the provider.
pub fn refresh_token_fingerprint(refresh_token: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    refresh_token.trim().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Record that the provider permanently rejected this refresh token, so
/// callers can skip re-attempting a refresh that cannot succeed.
pub fn record_permanent_rejection(
    provider_id: &str,
    refresh_token: &str,
    error: impl AsRef<str>,
) -> Result<()> {
    record_failure(provider_id, error)?;
    let mut record = get(provider_id).unwrap_or(ProviderRefreshRecord {
        last_attempt_ms: chrono::Utc::now().timestamp_millis(),
        last_success_ms: None,
        last_error: None,
        rejected_refresh_fingerprint: None,
        rejected_refresh_fingerprints: Vec::new(),
    });
    record.rejected_refresh_fingerprint = Some(refresh_token_fingerprint(refresh_token));
    upsert(provider_id, record)
}

/// True when this exact refresh token was already rejected as unrecoverable.
///
/// A newly minted token has a different fingerprint, so re-login re-enables
/// refresh immediately with no cache to clear.
pub fn refresh_token_is_known_rejected(provider_id: &str, refresh_token: &str) -> bool {
    if refresh_token.trim().is_empty() {
        return false;
    }
    let fingerprint = refresh_token_fingerprint(refresh_token);
    get(provider_id).is_some_and(|record| {
        record.rejected_refresh_fingerprint.as_ref() == Some(&fingerprint)
            || record.rejected_refresh_fingerprints.contains(&fingerprint)
    })
}

/// True when the provider's response describes an unrecoverable refresh token
/// (revoked, unknown, or otherwise permanently invalid) rather than a transient
/// network/5xx failure that is worth retrying.
pub fn error_is_permanent_rejection(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    if jcode_provider_core::transport::has_rejected_oauth_grant(&error) {
        return true;
    }
    [
        // Our cached rejection guard is just as permanent as the original
        // provider response, even though it no longer carries an OAuth code.
        "refresh token was previously rejected",
        "refresh token not found",
        "invalid refresh token",
        "token has been revoked",
        // Cursor answers a dead refresh token with an explicit logout request
        // rather than an OAuth error code.
        "requested logout/login",
        // OpenAI's user-facing phrasing for a revoked session.
        "your session has ended",
    ]
    .iter()
    .any(|marker| error.contains(marker))
}

pub fn format_record_label(record: &ProviderRefreshRecord) -> String {
    let age = age_label(record.last_attempt_ms);
    if let Some(error) = record.last_error.as_deref() {
        format!("failed {} ({})", age, error)
    } else if record.last_success_ms.is_some() {
        format!("ok {}", age)
    } else {
        format!("attempted {}", age)
    }
}

fn upsert(provider_id: &str, mut record: ProviderRefreshRecord) -> Result<()> {
    let _lock = super::account_store::lock_home_store(REFRESH_STATUS_FILE)?;
    let mut records = load_all();
    // Merge under the store lock so concurrent account refreshes cannot erase
    // each other's terminal rejections, even when their snapshots are stale.
    let mut rejected = std::collections::BTreeSet::new();
    if let Some(previous) = records.get(provider_id) {
        rejected.extend(previous.rejected_refresh_fingerprints.iter().cloned());
        rejected.extend(previous.rejected_refresh_fingerprint.iter().cloned());
    }
    rejected.extend(record.rejected_refresh_fingerprints);
    rejected.extend(record.rejected_refresh_fingerprint.iter().cloned());
    record.rejected_refresh_fingerprints = rejected.into_iter().collect();
    records.insert(provider_id.to_string(), record);
    crate::storage::write_json(&status_path()?, &records)
}

fn age_label(checked_at_ms: i64) -> String {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let delta_ms = now_ms.saturating_sub(checked_at_ms).max(0);
    let delta_secs = delta_ms / 1000;
    match delta_secs {
        0..=89 => "just now".to_string(),
        90..=3599 => format!("{}m ago", delta_secs / 60),
        3600..=86_399 => format!("{}h ago", delta_secs / 3600),
        _ => format!("{}d ago", delta_secs / 86_400),
    }
}

#[cfg(test)]
mod tests;
