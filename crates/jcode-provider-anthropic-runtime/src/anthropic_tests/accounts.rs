// Purpose: Exercise relogin, account switch and refresh races across cached sessions.
// Invariants: Restore the temporary account environment and reject a stale refresh after switching.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/accounts.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// The runtime-provider identity that `set_credential_mode` writes must decode
/// back to the exact same credential mode. This guards the model picker / header
/// widget from reporting OAuth when an API key is in use (or vice versa): the
/// env key is the single source of truth those surfaces read, so an asymmetric
/// mapping here would surface an inaccurate auth method to the user.
pub(super) fn assert_route_modes(oauth: &str, api_key: &str) {
    let previous = jcode_env::var_os("JCODE_RUNTIME_PROVIDER");

    jcode_base::env::set_var("JCODE_RUNTIME_PROVIDER", oauth);
    assert_eq!(
        AnthropicCredentialMode::from_runtime_env(jcode_provider_core::DualAuthProvider::Anthropic),
        AnthropicCredentialMode::OAuth,
        "OAuth selection must surface as the OAuth runtime identity"
    );

    jcode_base::env::set_var("JCODE_RUNTIME_PROVIDER", api_key);
    assert_eq!(
        AnthropicCredentialMode::from_runtime_env(jcode_provider_core::DualAuthProvider::Anthropic),
        AnthropicCredentialMode::ApiKey,
        "API-key selection must surface as the API-key runtime identity"
    );

    match previous {
        Some(value) => jcode_base::env::set_var("JCODE_RUNTIME_PROVIDER", value),
        None => jcode_base::env::remove_var("JCODE_RUNTIME_PROVIDER"),
    }
}

pub(super) async fn assert_auto_fallback(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _api_key = EnvVarGuard::set("ANTHROPIC_API_KEY", "test-anthropic-api-key");
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "auto");

    jcode_base::auth::claude::upsert_account(jcode_base::auth::claude::AnthropicAccount {
        record_id: None,
        label: "claude-1".to_string(),
        access: "expired-oauth-access".to_string(),
        refresh: String::new(),
        expires: 0,
        email: None,
        subscription_type: Some("max".to_string()),
        scopes: vec!["user:inference".to_string()],
    })
    .unwrap();

    let provider = AnthropicProvider::new();
    assert_eq!(
        provider.credential_mode_snapshot(),
        AnthropicCredentialMode::Auto
    );
    assert_eq!(provider.active_resolved_credential(), None);

    let (token, is_oauth) = provider.get_access_token().await.unwrap();
    assert_eq!(token, "test-anthropic-api-key");
    assert!(
        !is_oauth,
        "automatic fallback must use API-key request semantics"
    );
    assert_eq!(
        provider.active_resolved_credential(),
        Some(jcode_provider_core::ResolvedCredential::ApiKey),
        "Auto must expose the actual API fallback rather than credential presence"
    );
    assert_eq!(provider.fork().active_resolved_credential(), None);
    provider.invalidate_credentials().await;
    assert_eq!(provider.active_resolved_credential(), None);
}

pub(super) async fn assert_explicit_oauth(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _api_key = EnvVarGuard::set("ANTHROPIC_API_KEY", "test-anthropic-api-key");
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");

    jcode_base::auth::claude::upsert_account(jcode_base::auth::claude::AnthropicAccount {
        record_id: None,
        label: "claude-1".to_string(),
        access: "expired-oauth-access".to_string(),
        refresh: String::new(),
        expires: 0,
        email: None,
        subscription_type: Some("max".to_string()),
        scopes: vec!["user:inference".to_string()],
    })
    .unwrap();

    let provider = AnthropicProvider::new();
    assert_eq!(
        provider.credential_mode_snapshot(),
        AnthropicCredentialMode::OAuth
    );
    assert_eq!(
        provider.active_resolved_credential(),
        Some(jcode_provider_core::ResolvedCredential::Oauth)
    );

    let error = provider.get_access_token().await.unwrap_err().to_string();
    assert!(error.contains("expired"), "unexpected error: {error}");
}

pub(super) async fn assert_rejected_refresh(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    let refresh = "test-permanently-rejected-refresh";
    jcode_base::auth::refresh_state::record_permanent_rejection("claude", refresh, "invalid_grant")
        .unwrap();
    // The store assigns a numbered label on insertion. Reuse that label to
    // expire the active account, not a new, inactive second account.
    let mut label = String::new();
    for expired in [false, true] {
        label =
            jcode_base::auth::claude::upsert_account(jcode_base::auth::claude::AnthropicAccount {
                record_id: None,
                label,
                access: "test-live-access".into(),
                refresh: refresh.into(),
                expires: chrono::Utc::now().timestamp_millis()
                    + if expired { -60_000 } else { 120_000 },
                email: None,
                subscription_type: Some("max".into()),
                scopes: vec!["user:inference".into()],
            })
            .unwrap();
        let provider = AnthropicProvider::new();
        let result = provider.get_oauth_access_token().await;
        if expired {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("previously rejected")
            );
        } else {
            assert_eq!(result.unwrap(), ("test-live-access".into(), true));
        }
    }
}

/// A same-label relogin (`jcode login --provider claude` reusing the current
/// label for a different Claude account) must reach every live session,
/// including forks that already cached the previous account's token.
pub(super) async fn assert_relogin_in_forks(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);

    let label = jcode_base::auth::claude::upsert_account(oauth_account(
        "claude-1",
        "old-account-access",
        "old-account-refresh",
    ))
    .unwrap();

    let provider = AnthropicProvider::new();
    // Each fork owns an independent credential cache, like a second session.
    let fork = &AnthropicProvider::new();
    assert_eq!(
        provider.get_access_token().await.unwrap().0,
        "old-account-access"
    );
    assert_eq!(
        fork.get_access_token().await.unwrap().0,
        "old-account-access"
    );

    // Relogin stores a different account under the same label. The login
    // flow invalidates auth state the same way the CLI/TUI notify path does.
    jcode_base::auth::claude::upsert_account(oauth_account(
        &label,
        "new-account-access-token",
        "new-account-refresh-token",
    ))
    .unwrap();
    jcode_base::auth::AuthStatus::invalidate_cache();

    assert_eq!(
        provider.get_access_token().await.unwrap().0,
        "new-account-access-token",
        "the originating session must not keep the old account's cached token"
    );
    assert_eq!(
        fork.get_access_token().await.unwrap().0,
        "new-account-access-token",
        "other live sessions must not keep the old account's cached token"
    );
}

/// `/accounts switch` only reaches the requesting session's provider. Every
/// other live session must still pick up the newly active account on its next
/// request instead of reusing its cached token for hours.
pub(super) async fn assert_live_switch(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);

    let first = jcode_base::auth::claude::upsert_account(oauth_account(
        "claude-1",
        "first-account-access",
        "first-account-refresh",
    ))
    .unwrap();
    let second = jcode_base::auth::claude::upsert_account(oauth_account(
        "claude-2",
        "second-account-access",
        "second-account-refresh",
    ))
    .unwrap();
    jcode_base::auth::claude::set_active_account(&first).unwrap();

    let other_session = AnthropicProvider::new();
    assert_eq!(
        other_session.get_access_token().await.unwrap().0,
        "first-account-access"
    );

    jcode_base::auth::claude::set_active_account(&second).unwrap();

    assert_eq!(
        other_session.get_access_token().await.unwrap().0,
        "second-account-access"
    );
    jcode_base::auth::claude::set_active_account_override(None);
}

/// An external Claude Code relogin rewrites its credentials file without
/// notifying jcode. The next request must still use the new login.
pub(super) async fn assert_external_relogin(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);

    let path = home.join("external/.claude/.credentials.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let write_login = |access: &str| {
        let expires = chrono::Utc::now().timestamp_millis() + 8 * 60 * 60 * 1000;
        std::fs::write(
            &path,
            serde_json::json!({
                "claudeAiOauth": {
                    "accessToken": access,
                    "refreshToken": format!("{access}-refresh"),
                    "expiresAt": expires,
                    "scopes": ["user:inference"],
                    "subscriptionType": "max"
                }
            })
            .to_string(),
        )
        .unwrap();
    };
    write_login("claude-code-old-login");
    jcode_base::auth::claude::trust_external_auth_source(
        jcode_base::auth::claude::ExternalClaudeAuthSource::ClaudeCode,
    )
    .unwrap();

    let provider = AnthropicProvider::new();
    assert_eq!(
        provider.get_access_token().await.unwrap().0,
        "claude-code-old-login"
    );

    write_login("claude-code-new-login-other-account");

    assert_eq!(
        provider.get_access_token().await.unwrap().0,
        "claude-code-new-login-other-account"
    );
}

/// A token refresh that started for one Claude account and finishes after an
/// account switch must not cache or return the old account's bearer.
pub(super) async fn assert_switch_during_refresh(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);

    let first = jcode_base::auth::claude::upsert_account(oauth_account(
        "claude-1",
        "first-account-access",
        "first-account-refresh",
    ))
    .unwrap();
    let second = jcode_base::auth::claude::upsert_account(oauth_account(
        "claude-2",
        "second-account-access",
        "second-account-refresh",
    ))
    .unwrap();
    jcode_base::auth::claude::set_active_account(&first).unwrap();
    let source = (
        "first-account-access".to_string(),
        "first-account-refresh".to_string(),
    );
    let credentials = Arc::new(RwLock::new(None));

    // The refresh for the first account is in flight when the user switches.
    jcode_base::auth::claude::set_active_account(&second).unwrap();
    let bearer = commit_claude_refresh(
        &credentials,
        &AccountPinSlot::default(),
        source,
        refreshed_claude_tokens("first-account-refreshed", "first-account-rotated"),
    )
    .await
    .unwrap();

    assert_eq!(bearer, "second-account-access");
    assert!(
        credentials
            .read()
            .await
            .as_ref()
            .is_none_or(|cached| cached.access_token != "first-account-refreshed"),
        "the old account's refreshed token must not be cached for the new login"
    );
    jcode_base::auth::claude::set_active_account_override(None);
}

/// Without an account change the refreshed token is cached and returned, both
/// for a stored account (whose refresh is persisted) and an external source
/// (whose stored credential is not rewritten).
pub(super) async fn assert_refresh_commit(home: &std::path::Path) {
    let _home = EnvVarGuard::set("JCODE_HOME", home);
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "claude");
    jcode_base::auth::claude::set_active_account_override(None);

    let label = jcode_base::auth::claude::upsert_account(oauth_account(
        "claude-1",
        "account-access",
        "account-refresh",
    ))
    .unwrap();
    let source = ("account-access".to_string(), "account-refresh".to_string());
    let credentials = Arc::new(RwLock::new(None));

    // External-style: the store still holds the source credential.
    let bearer = commit_claude_refresh(
        &credentials,
        &AccountPinSlot::default(),
        source.clone(),
        refreshed_claude_tokens("account-refreshed-1", "account-rotated-1"),
    )
    .await
    .unwrap();
    assert_eq!(bearer, "account-refreshed-1");

    // Stored-account style: the refresh was persisted under the same label.
    jcode_base::auth::claude::upsert_account(oauth_account(
        &label,
        "account-refreshed-2",
        "account-rotated-2",
    ))
    .unwrap();
    let bearer = commit_claude_refresh(
        &credentials,
        &AccountPinSlot::default(),
        source,
        refreshed_claude_tokens("account-refreshed-2", "account-rotated-2"),
    )
    .await
    .unwrap();
    assert_eq!(bearer, "account-refreshed-2");
    assert_eq!(
        credentials.read().await.as_ref().unwrap().access_token,
        "account-refreshed-2"
    );
    jcode_base::auth::claude::set_active_account_override(None);
}

fn refreshed_claude_tokens(access: &str, refresh: &str) -> jcode_base::auth::oauth::OAuthTokens {
    jcode_base::auth::oauth::OAuthTokens {
        access_token: access.to_string(),
        refresh_token: refresh.to_string(),
        expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
        id_token: None,
        scopes: vec!["user:inference".to_string()],
    }
}
