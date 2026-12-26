// Purpose: Order live quota confirmations and denials with a daemon-specific sequence.
// Invariants: Reject results predating a newer denial and keep display-only cache hits out of recovery.
// Outbound module/file tree:
// crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/active.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/credential_cache_tests.rs
// ├── crates/jcode-base/src/usage/credential_keys.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── external: chrono [runtime]
// ├── external: serde_json [test]
// ├── external: std [runtime]
// ├── external: tokio [test]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/claude_code.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/tests/account_credentials.rs
// └── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
//! Successful live quota probes, kept separate from cached display snapshots.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

#[derive(Default)]
struct State {
    sequence: u64,
    unavailable: HashMap<String, u64>,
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
    state.unavailable.insert(key.into(), sequence);
    state.available.remove(key);
}

fn account_key(provider: &str, label: &str) -> String {
    if provider == "claude-code" {
        format!("claude-code::{label}")
    } else {
        crate::provider::models::provider_runtime_scope_key(provider, Some(label))
    }
}

pub(super) fn record_probe_outcome(
    provider: &str,
    label: &str,
    probe: (Instant, u64),
    has_headroom: bool,
) {
    if has_headroom && let Some(kind) = jcode_provider_core::AccountProviderKind::from_key(provider)
    {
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
        .unavailable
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
    if !has_headroom {
        state.unavailable.insert(key.clone(), probe.1);
        state.available.remove(&key);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_is_account_scoped_and_uses_probe_start_not_completion() {
        let mut started = begin_probe();
        started.0 -= std::time::Duration::from_secs(60);
        let before = chrono::Utc::now().timestamp_millis();
        record_probe_outcome("openai", "recovery-test", started, true);
        let at = confirmed_available_at("openai", "recovery-test").unwrap();
        assert!(at <= before - 59_000);
        assert!(confirmed_available_at("claude", "recovery-test").is_none());
        assert!(confirmed_available_at("openai", "other-recovery-test").is_none());
        record_probe_outcome(
            "openai",
            "recovery-test",
            (started.0 - std::time::Duration::from_secs(60), started.1),
            true,
        );
        assert_eq!(confirmed_available_at("openai", "recovery-test"), Some(at));
    }

    #[test]
    fn fresh_usage_clears_exhaustion_but_cannot_erase_a_newer_denial() {
        use jcode_provider_core::AccountProviderKind;
        // All tests share one ledger, and those that clear it hold this lock.
        let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let label = "recovery-ledger-test";
        let kind = AccountProviderKind::ClaudeCode;
        let mut old_probe = begin_probe();
        old_probe.0 -= std::time::Duration::from_secs(60);
        crate::provider::account_failover::record_account_exhausted(kind, label, None);
        record_probe_outcome("claude-code", label, old_probe, true);
        assert!(crate::provider::account_failover::account_exhausted(kind, label).is_some());
        assert!(confirmed_available_at("claude-code", label).is_none());
        record_probe_outcome("claude-code", label, begin_probe(), true);
        assert!(crate::provider::account_failover::account_exhausted(kind, label).is_none());
        assert!(confirmed_available_at("claude-code", label).is_some());
    }

    #[test]
    fn exhausted_probes_invalidate_recovery_and_fence_older_successes() {
        // It reads the account store, which refills the shared usage index.
        let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        for provider in ["claude", "openai", "claude-code"] {
            let label = "exhausted-recovery-order";
            record_probe_outcome(provider, label, begin_probe(), true);
            assert!(confirmed_available_at(provider, label).is_some());
            let old = begin_probe();
            record_probe_outcome(provider, label, begin_probe(), false);
            assert!(confirmed_available_at(provider, label).is_none());
            record_probe_outcome(provider, label, old, true);
            assert!(confirmed_available_at(provider, label).is_none());
            record_probe_outcome(provider, label, begin_probe(), true);
            let recovered = confirmed_available_at(provider, label).unwrap();
            record_probe_outcome(provider, label, old, false);
            assert_eq!(confirmed_available_at(provider, label), Some(recovered));
        }
    }
    #[test]
    fn usage_recovery_invalidates_success_and_rejects_inflight_probes_after_denial() {
        // It reads the account store, which refills the shared usage index.
        let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        for provider in ["openai", "claude"] {
            let label = "background-recovery-test";
            let find = || {
                confirmed_available_accounts()
                    .into_iter()
                    .find(|item| item.provider == provider && item.account_label == label)
            };
            let before_denial = begin_probe();
            record_probe_outcome(provider, label, before_denial, true);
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
            record_probe_outcome(provider, label, before_denial, true);
            assert!(find().is_none());
            let fresh = begin_probe();
            record_probe_outcome(provider, label, fresh, true);
            let recovered = find().unwrap().cursor.unwrap();
            assert_eq!(recovered.daemon, denied.daemon);
            assert!(recovered.sequence > denied.sequence);
            record_probe_outcome(provider, label, before_denial, true);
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

    async fn start_live_probe(
        provider: &'static str,
        label: &str,
        exhausted: bool,
    ) -> (
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/usage", listener.local_addr().unwrap());
        let percent = if exhausted { 100 } else { 25 };
        let body = if provider == "claude" {
            serde_json::json!({"five_hour":{"utilization":percent},"seven_day":{"utilization":25}})
        } else {
            serde_json::json!({"rate_limit":{"allowed":!exhausted,"primary_window":{"used_percent":percent,"limit_window_seconds":18000}}})
        }.to_string();
        let (received_tx, received) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 8192];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            received_tx.send(()).unwrap();
            released.await.unwrap();
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        });
        // Force a live request without invalidating the generation of other in-flight probes.
        super::super::cache::openai_usage_cache()
            .lock()
            .unwrap()
            .remove(&format!("label:{label}"));
        let _url = super::super::override_openai_usage_url_for_tests(url.clone());
        let label = label.to_owned();
        let task = tokio::spawn(async move {
            if provider == "claude" {
                super::super::fetch_anthropic_usage_data_uncached(
                    "fixture-only".into(),
                    super::super::anthropic_usage_cache_key("fixture-only", None),
                    &url,
                )
                .await
                .unwrap();
            } else {
                let credentials = crate::auth::codex::CodexCredentials {
                    access_token: "fixture-only".into(),
                    refresh_token: "fixture-only".into(),
                    id_token: None,
                    account_id: None,
                    expires_at: None,
                };
                let report = super::super::provider_fetch::fetch_openai_usage_for_account(
                    "OpenAI".into(),
                    credentials,
                    Some(&label),
                )
                .await;
                assert!(report.error.is_none(), "{:?}", report.error);
            }
            server.await.unwrap();
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), received)
            .await
            .unwrap()
            .unwrap();
        (release, task)
    }

    async fn finish_probe(
        probe: (
            tokio::sync::oneshot::Sender<()>,
            tokio::task::JoinHandle<()>,
        ),
    ) {
        probe.0.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), probe.1)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn usage_recovery_live_producers_order_exhaustion_and_late_success() {
        let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let claude_label = crate::auth::claude::upsert_account(
            super::super::credential_cache_tests::account("ordered-live-recovery", "fixture-only"),
        )
        .unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                for provider in ["claude", "openai"] {
                    let label = if provider == "claude" {
                        claude_label.as_str()
                    } else {
                        "ordered-live-recovery"
                    };
                    let other_provider = if provider == "claude" {
                        "openai"
                    } else {
                        "claude"
                    };
                    let find = |provider: &str, label: &str| {
                        confirmed_available_accounts()
                            .into_iter()
                            .find(|item| item.provider == provider && item.account_label == label)
                    };
                    record_probe_outcome(provider, "other-live-account", begin_probe(), true);
                    record_probe_outcome(other_provider, label, begin_probe(), true);
                    finish_probe(start_live_probe(provider, label, false).await).await;
                    assert!(find(provider, label).is_some());
                    let older_success = start_live_probe(provider, label, false).await;
                    finish_probe(start_live_probe(provider, label, true).await).await;
                    assert!(
                        find(provider, label).is_none(),
                        "{provider}: newer exhaustion must invalidate success"
                    );
                    finish_probe(older_success).await;
                    assert!(
                        find(provider, label).is_none(),
                        "{provider}: late older success must stay fenced"
                    );
                    assert!(find(provider, "other-live-account").is_some());
                    assert!(find(other_provider, label).is_some());
                    let older_exhausted = start_live_probe(provider, label, true).await;
                    finish_probe(start_live_probe(provider, label, false).await).await;
                    let recovered = find(provider, label).unwrap();
                    finish_probe(older_exhausted).await;
                    assert_eq!(find(provider, label), Some(recovered));
                }
            });
    }
}
