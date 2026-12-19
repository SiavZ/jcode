// Purpose: Refresh accounts sharing one grant alongside unrelated records and compare their cached usage.
// Invariants: Preserve distinct UUIDs and carry each committed record's own prior usage.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_refresh_transaction_tests/aliases.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction/exchange.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/anthropic_response.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/model.rs
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;

#[tokio::test]
async fn shared_grant_refresh_keeps_distinct_claude_records_and_grants() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for initiator in 0..2 {
        let original = login("first", "original-refresh");
        let alias = login("second", "original-refresh");
        let separate = login("separate-grant", "separate-refresh");
        let mut other_identity = login("other-identity", "original-refresh");
        other_identity.email = Some("other@example.invalid".into());
        seed();
        let mut before = claude::load_auth_file().unwrap();
        before.anthropic_accounts = vec![original, alias, separate, other_identity];
        before.active_anthropic_account = Some("first".into());
        claude::save_auth_file(&before).unwrap();
        let captured = before.anthropic_accounts[..2]
            .iter()
            .map(|account| {
                let pin = crate::auth::account_pins::claude_pin(&account.label).unwrap();
                match claude::source_for_pin(&pin).unwrap() {
                    claude::ClaudeRefreshSource::Saved(saved) => saved,
                    _ => panic!("expected a captured saved grant"),
                }
            })
            .collect::<Vec<_>>();
        let label = &before.anthropic_accounts[initiator].label;
        let pin = crate::auth::account_pins::claude_pin(label).unwrap();
        let polled = std::cell::Cell::new(false);
        let result = refresh_claude_pin_tokens_with("original-refresh", &pin, async {
            polled.set(true);
            Ok(rotated())
        })
        .await;
        assert!(
            polled.get(),
            "the actual request transaction must receive the rotated tokens"
        );
        assert!(result.is_ok(), "shared grant refresh failed: {result:?}");
        for saved in captured {
            assert_eq!(saved.reload().unwrap().refresh, "rotated-refresh");
        }
        let saved = claude::load_auth_file().unwrap();
        assert_eq!(
            saved.active_anthropic_account,
            before.active_anthropic_account
        );
        assert_eq!(
            saved.anthropic_accounts.len(),
            before.anthropic_accounts.len()
        );
        for (index, (saved, original)) in saved
            .anthropic_accounts
            .iter()
            .zip(&before.anthropic_accounts)
            .enumerate()
        {
            assert_eq!(saved.record_id, original.record_id);
            assert_eq!(saved.label, original.label);
            assert_eq!(saved.email, original.email);
            assert_eq!(saved.subscription_type, original.subscription_type);
            assert_eq!(saved.scopes, original.scopes);
            if index < 2 {
                assert_eq!(saved.access, "rotated-access");
                assert_eq!(saved.refresh, "rotated-refresh");
                assert_eq!(saved.expires, 9000);
            } else {
                assert_eq!(
                    serde_json::to_value(saved).unwrap(),
                    serde_json::to_value(original).unwrap()
                );
            }
        }
    }
}

#[tokio::test]
async fn shared_grant_refresh_carries_usage_from_each_committed_record() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _global = EnvGuard::set(
        "JCODE_GLOBAL_HOME",
        Some(sandbox.root().join("global").as_os_str()),
    );
    seed();
    let mut auth = claude::load_auth_file().unwrap();
    auth.anthropic_accounts[0].access = "shared-quota-primary-access".into();
    let mut alias = auth.anthropic_accounts[0].clone();
    alias.record_id = Some(uuid::Uuid::new_v4().to_string());
    alias.label = "shared-quota-alias".into();
    alias.access = "shared-quota-alias-access".into();
    auth.anthropic_accounts.push(alias);
    claude::save_auth_file(&auth).unwrap();
    let reset = (chrono::Utc::now() + chrono::Duration::days(1))
        .timestamp()
        .to_string();
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in [
        ("anthropic-ratelimit-unified-5h-utilization", "0.8"),
        ("anthropic-ratelimit-unified-7d-utilization", "0.8"),
        ("anthropic-ratelimit-unified-5h-reset", reset.as_str()),
        ("anthropic-ratelimit-unified-7d-reset", reset.as_str()),
    ] {
        headers.insert(name, value.parse().unwrap());
    }
    for account in &auth.anthropic_accounts {
        crate::usage::record_anthropic_response_limits(
            &account.access,
            Some(&account.label),
            &headers,
        );
    }
    let path = sandbox.root().join("anthropic_usage_cache.json");
    let mut stored: serde_json::Value = crate::storage::read_json(&path).unwrap();
    let old_keys = stored
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(old_keys.len(), 2);
    let deadline = chrono::Utc::now().timestamp_millis() + 7_200_000;
    for (index, entry) in stored.as_object_mut().unwrap().values_mut().enumerate() {
        entry["retry_not_before_ms"] = serde_json::json!(deadline - index as i64 * 3_600_000);
    }
    crate::storage::write_json_secret(&path, &stored).unwrap();
    for account in &auth.anthropic_accounts {
        crate::usage::record_anthropic_response_limits(
            &account.access,
            Some(&account.label),
            &headers,
        );
    }
    let pin = crate::auth::account_pins::claude_pin("work").unwrap();
    let mut tokens = rotated();
    tokens.access_token = "shared-quota-rotated-access".into();
    refresh_claude_pin_tokens_with("original-refresh", &pin, async { Ok(tokens) })
        .await
        .unwrap();
    let stored: serde_json::Value = crate::storage::read_json(&path).unwrap();
    assert!(
        old_keys
            .iter()
            .all(|key| !stored.as_object().unwrap().contains_key(key))
    );
    assert_eq!(stored.as_object().unwrap().len(), 1);
    assert_eq!(
        stored.as_object().unwrap().values().next().unwrap()["retry_not_before_ms"].as_i64(),
        Some(deadline)
    );
    for account in &auth.anthropic_accounts {
        assert!(
            crate::usage::cached_account_usage_snapshot(
                crate::usage::MultiAccountProviderKind::Anthropic,
                &account.label
            )
            .is_some()
        );
    }
}
