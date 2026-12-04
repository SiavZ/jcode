//! Successful live quota probes, kept separate from cached display snapshots.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

#[derive(Default)]
struct State {
    sequence: u64,
    denied: HashMap<String, u64>,
    available: HashMap<String, (jcode_protocol::AccountUsageRecovery, i64)>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);
static DAEMON: LazyLock<String> = LazyLock::new(|| uuid::Uuid::new_v4().to_string());

fn state() -> std::sync::MutexGuard<'static, State> {
    match STATE.lock() {
        Ok(state) => state,
        Err(error) => {
            crate::logging::warn(&format!("Usage recovery lock poisoned: {error}"));
            error.into_inner()
        }
    }
}

pub fn usage_recovery_cursor() -> jcode_protocol::UsageRecoveryCursor {
    jcode_protocol::UsageRecoveryCursor {
        daemon: DAEMON.clone(),
        sequence: state().sequence,
    }
}

pub(super) fn begin_probe() -> (Instant, u64) {
    let mut state = state();
    state.sequence = state.sequence.saturating_add(1);
    (Instant::now(), state.sequence)
}

pub(crate) fn record_denial(key: &str) {
    let mut state = state();
    state.sequence = state.sequence.saturating_add(1);
    let sequence = state.sequence;
    state.denied.insert(key.into(), sequence);
    state.available.remove(key);
}

fn account_key(provider: &str, label: &str) -> String {
    if provider == "claude-code" {
        format!("claude-code::{label}")
    } else {
        crate::provider::models::provider_runtime_scope_key(provider, Some(label))
    }
}

pub(super) fn record_available(provider: &str, label: &str, probe: (Instant, u64)) {
    if let Some(kind) = jcode_provider_core::AccountProviderKind::from_key(provider) {
        crate::provider::models::clear_quota_unavailability_observed_before(
            provider, label, probe.0,
        );
        crate::provider::account_failover::clear_account_exhausted_before(kind, label, probe.0);
        if crate::provider::account_failover::account_exhausted(kind, label).is_some()
            || crate::provider::models::provider_unavailability_detail_for_account_label(
                provider,
                Some(label),
            )
            .is_some()
        {
            return;
        }
    }
    let key = account_key(provider, label);
    let mut state = state();
    if state
        .denied
        .get(&key)
        .is_some_and(|denied| probe.1 <= *denied)
        || state
            .available
            .get(&key)
            .and_then(|(item, _)| item.cursor.as_ref())
            .is_some_and(|cursor| cursor.sequence >= probe.1)
    {
        return;
    }
    let at = chrono::Utc::now().timestamp_millis()
        - i64::try_from(probe.0.elapsed().as_millis()).unwrap_or(i64::MAX);
    state.available.insert(
        key,
        (
            jcode_protocol::AccountUsageRecovery {
                provider: provider.into(),
                account_label: label.into(),
                // Legacy clients must not interpret a causal confirmation as wall-clock evidence.
                checked_at_unix_ms: 0,
                cursor: Some(jcode_protocol::UsageRecoveryCursor {
                    daemon: DAEMON.clone(),
                    sequence: probe.1,
                }),
            },
            at,
        ),
    );
}

/// The daemon's local probe-start time, retained for automatic turn resumption.
pub fn confirmed_available_at(provider: &str, label: &str) -> Option<i64> {
    let key = account_key(provider, label);
    state().available.get(&key).map(|(_, at)| *at)
}

/// Cached reports never advance a live probe's causal order.
pub fn confirmed_available_accounts() -> Vec<jcode_protocol::AccountUsageRecovery> {
    state()
        .available
        .values()
        .map(|(item, _)| item.clone())
        .collect()
}

pub async fn refresh_usage_limit_recovery(provider: &str, label: &str) {
    if provider == "claude-code" {
        super::claude_code::refresh_recovery(label).await;
    } else {
        if tokio::time::timeout(
            std::time::Duration::from_secs(20),
            super::fetch_saved_account_usage(provider, label),
        )
        .await
        .is_err()
        {
            crate::logging::debug("Usage recovery probe timed out");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_is_account_scoped_and_uses_probe_start_not_completion() {
        let mut started = begin_probe();
        started.0 -= std::time::Duration::from_secs(60);
        let before = chrono::Utc::now().timestamp_millis();
        record_available("openai", "recovery-test", started);
        let at = confirmed_available_at("openai", "recovery-test").unwrap();
        assert!(at <= before - 59_000);
        assert!(confirmed_available_at("claude", "recovery-test").is_none());
        assert!(confirmed_available_at("openai", "other-recovery-test").is_none());
        record_available(
            "openai",
            "recovery-test",
            (started.0 - std::time::Duration::from_secs(60), started.1),
        );
        assert_eq!(confirmed_available_at("openai", "recovery-test"), Some(at));
    }

    #[test]
    fn fresh_usage_clears_exhaustion_but_cannot_erase_a_newer_denial() {
        use jcode_provider_core::AccountProviderKind;
        let label = "recovery-ledger-test";
        let kind = AccountProviderKind::ClaudeCode;
        let mut old_probe = begin_probe();
        old_probe.0 -= std::time::Duration::from_secs(60);
        crate::provider::account_failover::record_account_exhausted(kind, label, None);
        record_available("claude-code", label, old_probe);
        assert!(crate::provider::account_failover::account_exhausted(kind, label).is_some());
        assert!(confirmed_available_at("claude-code", label).is_none());
        record_available("claude-code", label, begin_probe());
        assert!(crate::provider::account_failover::account_exhausted(kind, label).is_none());
        assert!(confirmed_available_at("claude-code", label).is_some());
    }
    #[test]
    fn usage_recovery_invalidates_success_and_rejects_inflight_probes_after_denial() {
        for provider in ["openai", "claude"] {
            let label = "background-recovery-test";
            let find = || {
                confirmed_available_accounts()
                    .into_iter()
                    .find(|item| item.provider == provider && item.account_label == label)
            };
            let before_denial = begin_probe();
            record_available(provider, label, before_denial);
            assert!(find().is_some());
            crate::provider::models::record_provider_unavailable_for_account_label(
                provider,
                Some(label),
                "usage_limit_reached",
            );
            let denied = usage_recovery_cursor();
            assert!(
                find().is_none(),
                "a later denial invalidates a published success"
            );
            // Even explicitly clearing the cooldown must not revive an in-flight old probe.
            if provider == "openai" {
                crate::provider::models::clear_openai_provider_unavailability_for_account_label(
                    Some(label),
                );
            } else {
                crate::provider::models::clear_claude_provider_unavailability_for_account_label(
                    Some(label),
                );
            }
            record_available(provider, label, before_denial);
            assert!(find().is_none());
            let fresh = begin_probe();
            record_available(provider, label, fresh);
            let recovered = find().unwrap().cursor.unwrap();
            assert_eq!(recovered.daemon, denied.daemon);
            assert!(recovered.sequence > denied.sequence);
            record_available(provider, label, before_denial);
            assert_eq!(find().unwrap().cursor, Some(recovered));
            crate::provider::models::record_provider_unavailable_for_account_label(
                provider,
                Some("another-recovery-account"),
                "usage_limit_reached",
            );
            assert!(
                find().is_some(),
                "another login cannot invalidate this account"
            );
        }
    }
}
