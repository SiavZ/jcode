// Purpose: Verify credential identity change detection, per-provider reporting and external Claude Code and Codex relogins.
// Invariants: Ignore token refreshes and suppress only the announcing provider.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/credential_watch/tests.rs
// ├── crates/jcode-app-core/src/server/credential_watch.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

fn id(anthropic: Option<&str>, openai: Option<&str>) -> CredentialIdentity {
    CredentialIdentity {
        anthropic: anthropic.map(str::to_string),
        openai: openai.map(str::to_string),
        ..Default::default()
    }
}

#[test]
fn announcement_suppresses_only_its_own_provider() {
    let before = id(Some("claude-otter|a@x|max"), Some("openai-fox|b@x|acct1"));
    let both = id(Some("claude-fox|c@x|max"), Some("openai-fox|z@x|acct9"));
    // Poll tick: everything that changed is published.
    assert_eq!(
        providers_to_publish(&before, &both, None),
        vec!["anthropic", "openai"]
    );
    // In-process Claude login races an external Codex relogin.
    assert_eq!(
        providers_to_publish(&before, &both, Some(Some("claude"))),
        vec!["openai"]
    );
    assert_eq!(
        providers_to_publish(&before, &both, Some(Some("anthropic"))),
        vec!["openai"]
    );
    // And the reverse.
    assert_eq!(
        providers_to_publish(&before, &both, Some(Some("openai"))),
        vec!["anthropic"]
    );
    // A login for an unwatched provider covers neither.
    assert_eq!(
        providers_to_publish(&before, &both, Some(Some("groq"))),
        vec!["anthropic", "openai"]
    );
    // A provider-less announcement covers every provider.
    assert!(providers_to_publish(&before, &both, Some(None)).is_empty());
}

/// An external relogin under the same label must not inherit the previous
/// login's usage-limit marker, or the precheck keeps skipping Claude.
#[test]
fn external_claude_change_clears_previous_login_state() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let _ = &sandbox;
    crate::provider::record_provider_unavailable_for_account("claude", "usage limit");
    crate::provider::record_provider_unavailable_for_account("openai", "quota");
    assert!(crate::provider::provider_unavailability_detail_for_account("claude").is_some());

    apply_external_change("anthropic");
    assert!(
        crate::provider::provider_unavailability_detail_for_account("claude").is_none(),
        "old Claude login's marker must be cleared"
    );
    assert!(
        crate::provider::provider_unavailability_detail_for_account("openai").is_some(),
        "an unchanged provider keeps its marker"
    );

    apply_external_change("openai");
    assert!(crate::provider::provider_unavailability_detail_for_account("openai").is_none());
}

#[test]
fn identity_change_is_reported_per_provider() {
    let before = id(Some("claude-otter|a@x|max"), Some("openai-fox|b@x|acct1"));
    assert!(changed_providers(&before, &before.clone()).is_empty());
    let swapped = id(Some("claude-fox|c@x|max"), Some("openai-fox|b@x|acct1"));
    assert_eq!(changed_providers(&before, &swapped), vec!["anthropic"]);
    let relogin_same_label = id(Some("claude-otter|a@x|max"), Some("openai-fox|z@x|acct9"));
    assert_eq!(
        changed_providers(&before, &relogin_same_label),
        vec!["openai"]
    );
}

#[test]
fn fingerprint_ignores_token_refresh() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let _ = &sandbox;
    let account = |access: &str, email: &str| crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: "claude-otter".to_string(),
        access: access.to_string(),
        refresh: format!("refresh-{access}"),
        expires: 1,
        email: Some(email.to_string()),
        subscription_type: Some("max".to_string()),
        scopes: Vec::new(),
    };
    crate::auth::claude::upsert_account(account("tok-1", "a@example.com")).expect("save");
    let first = current_identity();
    assert!(first.anthropic.is_some());

    // Token refresh: same account, new tokens. Not an account change.
    crate::auth::claude::upsert_account(account("tok-2", "a@example.com")).expect("save");
    assert!(changed_providers(&first, &current_identity()).is_empty());

    // Same label, different account (relogin to another subscription).
    crate::auth::claude::upsert_account(account("tok-3", "b@example.com")).expect("save");
    assert_eq!(
        changed_providers(&first, &current_identity()),
        vec!["anthropic"]
    );
}

/// A pinned window uses one stored account, not the default. A relogin
/// of that account (same label, different subscription) must be reported
/// with its label, even though the default route's identity is unchanged.
/// A token refresh of any stored account is not a change.
#[test]
fn credential_watch_reports_changed_label() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let _ = &sandbox;
    let account = |label: &str, access: &str, email: &str| crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: label.to_string(),
        access: access.to_string(),
        refresh: format!("refresh-{access}"),
        expires: 1,
        email: Some(email.to_string()),
        subscription_type: Some("max".to_string()),
        scopes: Vec::new(),
    };
    crate::auth::claude::upsert_account(account("claude-otter", "o1", "otter@x")).expect("save");
    crate::auth::claude::upsert_account(account("claude-fox", "f1", "fox@x")).expect("save");
    let first = current_identity();

    // Token refresh of the non-default account: nothing to report.
    crate::auth::claude::upsert_account(account("claude-fox", "f2", "fox@x")).expect("save");
    assert!(changed_credentials(&first, &current_identity()).is_empty());

    // Relogin of claude-fox to another subscription. otter is still the
    // default, so only the fox label changed.
    crate::auth::claude::upsert_account(account("claude-fox", "f3", "new-fox@x")).expect("save");
    assert_eq!(
        changes_to_publish(&first, &current_identity(), None),
        vec![CredentialChange {
            provider: "anthropic",
            account_label: Some("claude-fox".to_string()),
        }]
    );
    // The provider-level summary still reports Claude.
    assert_eq!(
        providers_to_publish(&first, &current_identity(), None),
        vec!["anthropic"]
    );

    // Adding a third account reports that label only.
    let before_add = current_identity();
    crate::auth::claude::upsert_account(account("claude-panda", "p1", "panda@x")).expect("save");
    assert_eq!(
        changed_credentials(&before_add, &current_identity()),
        vec![CredentialChange {
            provider: "anthropic",
            account_label: Some("claude-panda".to_string()),
        }]
    );
}

fn write_claude_code_login(path: &std::path::Path, access: &str, refresh: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let expires = chrono::Utc::now().timestamp_millis() + 8 * 60 * 60 * 1000;
    std::fs::write(
        path,
        serde_json::json!({
            "claudeAiOauth": {
                "accessToken": access,
                "refreshToken": refresh,
                "expiresAt": expires,
                "scopes": ["user:inference"],
                "subscriptionType": "max"
            }
        })
        .to_string(),
    )
    .unwrap();
}

/// Claude Code rewrites its trusted credentials file on its own relogin.
/// jcode's auth.json is untouched, yet requests now use a different
/// account, so the watcher must report it. A plain access-token refresh of
/// the same login must not be reported.
#[test]
fn external_claude_code_relogin_is_an_identity_change() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let path = sandbox.external_dir().join(".claude/.credentials.json");
    write_claude_code_login(&path, "cc-access-A", "cc-refresh-A");
    crate::auth::claude::trust_external_auth_source(
        crate::auth::claude::ExternalClaudeAuthSource::ClaudeCode,
    )
    .expect("trust");
    let first = current_identity();
    assert!(first.anthropic.is_some());

    write_claude_code_login(&path, "cc-access-A2", "cc-refresh-A");
    assert!(
        changed_providers(&first, &current_identity()).is_empty(),
        "access-token refresh of the same login is not an account change"
    );

    write_claude_code_login(&path, "cc-access-B", "cc-refresh-B");
    assert_eq!(
        changed_providers(&first, &current_identity()),
        vec!["anthropic"]
    );
    let serialized = format!("{:?}", current_identity());
    assert!(!serialized.contains("cc-refresh-B") && !serialized.contains("cc-access-B"));
}

/// Same for a trusted legacy Codex `~/.codex/auth.json` login.
#[test]
fn external_codex_relogin_is_an_identity_change() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    let path = sandbox.external_dir().join(".codex/auth.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let write = |access: &str, refresh: &str| {
        std::fs::write(
            &path,
            serde_json::json!({
                "tokens": {
                    "access_token": access,
                    "refresh_token": refresh,
                    "expires_at": chrono::Utc::now().timestamp_millis() + 8 * 60 * 60 * 1000
                }
            })
            .to_string(),
        )
        .unwrap();
    };
    write("codex-access-A", "codex-refresh-A");
    crate::auth::codex::trust_legacy_auth_for_future_use().expect("trust");
    let first = current_identity();
    assert!(first.openai.is_some());

    write("codex-access-A2", "codex-refresh-A");
    assert!(changed_providers(&first, &current_identity()).is_empty());

    write("codex-access-B", "codex-refresh-B");
    assert_eq!(
        changed_providers(&first, &current_identity()),
        vec!["openai"]
    );
}
