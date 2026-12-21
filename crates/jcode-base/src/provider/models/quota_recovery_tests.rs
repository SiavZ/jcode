// Purpose: Check quota recovery, cooldown timestamps and concurrent denials for separate pool keys.
// Invariants: A successful request cannot clear a later denial. Auth, transport and billing failures survive quota recovery.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models/quota_recovery_tests.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// └── external: std [test]
use super::*;

#[test]
fn pool_cooldown_snapshot_is_stable_account_scoped_and_expires() {
    let label = "routing-cooldown-snapshot-test";
    let key = format!("claude:{label}");
    let scope = provider_runtime_scope_key("claude", Some(label));
    let observed_at = SystemTime::UNIX_EPOCH + Duration::from_secs(1234);
    ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS
        .write()
        .unwrap()
        .insert(
            scope.clone(),
            RuntimeProviderUnavailability {
                generation: 1,
                reason: "429 quota exhausted".into(),
                recorded_at: Instant::now(),
                observed_at,
            },
        );
    let expected = (1234 + PROVIDER_RUNTIME_UNAVAILABLE_TTL.as_secs()) * 1000;
    assert_eq!(
        provider_unavailable_until_unix_ms_for_pool_key(&key),
        Some(expected)
    );
    assert_eq!(
        provider_unavailable_until_unix_ms_for_pool_key(&key),
        Some(expected)
    );
    assert_eq!(
        provider_unavailable_until_unix_ms_for_pool_key("claude:routing-cooldown-other-test"),
        None
    );
    ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS
        .write()
        .unwrap()
        .get_mut(&scope)
        .unwrap()
        .observed_at =
        SystemTime::UNIX_EPOCH - PROVIDER_RUNTIME_UNAVAILABLE_TTL - Duration::from_secs(1);
    assert_eq!(provider_unavailable_until_unix_ms_for_pool_key(&key), None);
    ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS
        .write()
        .unwrap()
        .get_mut(&scope)
        .unwrap()
        .recorded_at = Instant::now() - PROVIDER_RUNTIME_UNAVAILABLE_TTL - Duration::from_secs(1);
    assert_eq!(provider_unavailable_until_unix_ms_for_pool_key(&key), None);
    assert!(
        !ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS
            .read()
            .unwrap()
            .contains_key(&scope)
    );
}

#[test]
fn metered_pool_cooldown_uses_its_own_provider_scope() {
    let pool_key = "routing-api-snapshot-test";
    let scope = provider_runtime_scope_key(pool_key, None);
    record_provider_unavailable_for_key(scope.clone(), "quota exhausted");
    assert!(provider_unavailable_until_unix_ms_for_pool_key(pool_key).is_some());
    ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS
        .write()
        .unwrap()
        .remove(&scope);
}

#[test]
fn cached_quota_guard_does_not_create_or_replace_a_runtime_denial() {
    let label = Some("cached-quota-guard-test");
    let guard = "Anthropic (m***@example.org) is unavailable: OAuth usage exhausted";
    record_provider_unavailable_for_account_label("claude", label, guard);
    assert!(provider_unavailability_detail_for_account_label("claude", label).is_none());
    record_provider_unavailable_for_account_label("claude", label, "401 unauthorized");
    record_provider_unavailable_for_account_label("claude", label, "OAuth usage exhausted");
    assert!(
        provider_unavailability_detail_for_account_label("claude", label)
            .unwrap()
            .contains("401 unauthorized")
    );
    clear_claude_provider_unavailability_for_account_label(label);
}

#[test]
fn successful_request_preserves_a_concurrent_sessions_newer_denial() {
    let label = "request-recovery-race-test";
    let started = Instant::now();
    record_provider_unavailable_for_account_label("claude", Some(label), "429 rate limit");
    clear_provider_unavailability_after_request("claude", Some(label), started);
    assert!(provider_unavailability_detail_for_account_label("claude", Some(label)).is_some());
    clear_provider_unavailability_after_request("claude", Some(label), Instant::now());
    assert!(provider_unavailability_detail_for_account_label("claude", Some(label)).is_none());
}

#[test]
fn live_quota_recovery_is_account_scoped_and_preserves_newer_failures() {
    let label = "usage-recovery-scope-test";
    let other = "usage-recovery-other-test";
    record_provider_unavailable_for_account_label("openai", Some(label), "usage_limit_reached");
    record_provider_unavailable_for_account_label("openai", Some(other), "quota exhausted");
    record_provider_unavailable_for_account_label("claude", Some(label), "quota exhausted");
    let started = Instant::now();
    clear_quota_unavailability_observed_before("openai", label, started);
    assert!(provider_unavailability_detail_for_account_label("openai", Some(label)).is_none());
    assert!(provider_unavailability_detail_for_account_label("openai", Some(other)).is_some());
    assert!(provider_unavailability_detail_for_account_label("claude", Some(label)).is_some());

    record_provider_unavailable_for_account_label("openai", Some(label), "usage_limit_reached");
    clear_quota_unavailability_observed_before("openai", label, started);
    assert!(provider_unavailability_detail_for_account_label("openai", Some(label)).is_some());
    clear_openai_provider_unavailability_for_account_label(Some(label));
    clear_openai_provider_unavailability_for_account_label(Some(other));
    clear_claude_provider_unavailability_for_account_label(Some(label));
}

#[test]
fn live_quota_recovery_preserves_auth_transport_and_billing_failures() {
    let label = "usage-recovery-failure-test";
    for reason in [
        "401 unauthorized",
        "HTTP 401: quota lookup failed",
        "quota lookup failed (403)",
        "authentication failed",
        "403 forbidden",
        "connection failed",
        "network timeout",
        "billing quota exhausted",
        "insufficient credit",
        "unknown failure",
        "quota lookup unauthorized",
        "429 Too Many Requests",
        "rate limit",
        "rate-limited due to requests per minute",
    ] {
        record_provider_unavailable_for_account_label("claude", Some(label), reason);
        clear_quota_unavailability_observed_before("claude", label, Instant::now());
        assert!(
            provider_unavailability_detail_for_account_label("claude", Some(label)).is_some(),
            "{reason}"
        );
    }
    clear_claude_provider_unavailability_for_account_label(Some(label));
    for reason in [
        "usage_limit_reached",
        "usage limit reached",
        "quota exhausted",
        "account is out of usage",
        "[account-usage-limit resets_at=4000000000]",
        "[account-usage-limit resets_at=1797878401]",
        "[account-usage-limit resets_at=1797878403]",
    ] {
        assert!(is_quota_failure(reason), "{reason}");
    }
}
