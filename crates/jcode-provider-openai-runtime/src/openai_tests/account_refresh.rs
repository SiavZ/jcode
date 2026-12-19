// Purpose: Simulate relogin, account replacement, fork pinning and refresh with a local OAuth endpoint.
// Invariants: A stale completion cannot replace a newer login. A pinned refresh writes back only to its own account.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/account_refresh.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/provider_setup.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]

fn stored_openai_account(
    label: &str,
    access: &str,
    refresh: &str,
) -> jcode_base::auth::codex::OpenAiAccount {
    jcode_base::auth::codex::OpenAiAccount {
        record_id: None,
        label: label.to_string(),
        access_token: access.to_string(),
        refresh_token: refresh.to_string(),
        id_token: None,
        account_id: Some(format!("{access}-acct")),
        expires_at: Some(chrono::Utc::now().timestamp_millis() + 8 * 60 * 60 * 1000),
        email: None,
    }
}

fn openai_session_from_store() -> OpenAIProvider {
    OpenAIProvider::new(jcode_base::auth::codex::load_credentials().expect("stored OpenAI login"))
}

/// A relogin that stores a different ChatGPT account under the same label
/// must reach every live session, not just one that got a reload.
#[tokio::test]
async fn openai_same_label_relogin_replaces_token_in_every_live_session() {
    let _lock = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "openai");
    let _api_key = EnvVarGuard::remove("OPENAI_API_KEY");
    jcode_base::auth::codex::set_active_account_override(None);

    let label = jcode_base::auth::codex::upsert_account(stored_openai_account(
        "openai-1",
        "old-openai-access",
        "old-openai-refresh",
    ))
    .unwrap();
    let session = openai_session_from_store();
    let other_session = openai_session_from_store();
    assert_eq!(
        session.resolve_access_token().await.unwrap(),
        "old-openai-access"
    );

    jcode_base::auth::codex::upsert_account(stored_openai_account(
        &label,
        "new-openai-access",
        "new-openai-refresh",
    ))
    .unwrap();
    jcode_base::auth::AuthStatus::invalidate_cache();

    assert_eq!(
        session.resolve_access_token().await.unwrap(),
        "new-openai-access"
    );
    assert_eq!(
        other_session.resolve_access_token().await.unwrap(),
        "new-openai-access"
    );
}

/// `/accounts switch` only invalidates the requesting session. Every other
/// live session must use the newly active account on its next request.
#[tokio::test]
async fn openai_account_switch_replaces_token_in_other_live_sessions() {
    let _lock = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "openai");
    let _api_key = EnvVarGuard::remove("OPENAI_API_KEY");
    jcode_base::auth::codex::set_active_account_override(None);

    let first = jcode_base::auth::codex::upsert_account(stored_openai_account(
        "openai-1",
        "first-openai-access",
        "first-openai-refresh",
    ))
    .unwrap();
    let second = jcode_base::auth::codex::upsert_account(stored_openai_account(
        "openai-2",
        "second-openai-access",
        "second-openai-refresh",
    ))
    .unwrap();
    jcode_base::auth::codex::set_active_account(&first).unwrap();
    let other_session = openai_session_from_store();
    assert_eq!(
        other_session.resolve_access_token().await.unwrap(),
        "first-openai-access"
    );

    jcode_base::auth::codex::set_active_account(&second).unwrap();

    assert_eq!(
        other_session.resolve_access_token().await.unwrap(),
        "second-openai-access"
    );
    jcode_base::auth::codex::set_active_account_override(None);
}

/// An external Codex CLI relogin rewrites ~/.codex/auth.json without telling
/// jcode. The next request must still use the new login.
#[tokio::test]
async fn openai_external_codex_relogin_replaces_token() {
    let _lock = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "openai");
    let _api_key = EnvVarGuard::remove("OPENAI_API_KEY");
    let _legacy = EnvVarGuard::set("JCODE_ALLOW_CODEX_LEGACY_AUTH", "1");
    jcode_base::auth::codex::set_active_account_override(None);

    let path = temp.path().join("external/.codex/auth.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let write_login = |access: &str| {
        std::fs::write(
            &path,
            serde_json::json!({
                "tokens": {
                    "access_token": access,
                    "refresh_token": format!("{access}-refresh"),
                    "account_id": format!("{access}-acct"),
                    "expires_at": chrono::Utc::now().timestamp_millis() + 8 * 60 * 60 * 1000
                }
            })
            .to_string(),
        )
        .unwrap();
    };
    write_login("codex-old-login");
    let session = openai_session_from_store();
    assert_eq!(
        session.resolve_access_token().await.unwrap(),
        "codex-old-login"
    );

    write_login("codex-new-login-other-account");

    assert_eq!(
        session.resolve_access_token().await.unwrap(),
        "codex-new-login-other-account"
    );
}

/// A token refresh that started for one account and finishes after the session
/// moved to another account must not overwrite the new account's bearer while
/// keeping the new account id.
#[tokio::test]
async fn openai_refresh_finishing_after_account_switch_keeps_new_credentials() {
    let credentials = Arc::new(RwLock::new(CodexCredentials {
        access_token: "new-account-access".to_string(),
        refresh_token: "new-account-refresh".to_string(),
        id_token: None,
        account_id: Some("new-account-id".to_string()),
        expires_at: Some(chrono::Utc::now().timestamp_millis() + 8 * 60 * 60 * 1000),
    }));
    // The refresh began from the old account's refresh token, before the switch.
    let refreshed = jcode_base::auth::oauth::OAuthTokens {
        access_token: "old-account-refreshed-access".to_string(),
        refresh_token: "old-account-rotated-refresh".to_string(),
        expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
        id_token: None,
        scopes: Vec::new(),
    };

    let bearer = super::openai_stream_runtime::commit_openai_refresh(
        &credentials,
        "old-account-refresh",
        refreshed,
    )
    .await;

    let cached = credentials.read().await;
    assert_eq!(bearer, "new-account-access");
    assert_eq!(cached.access_token, "new-account-access");
    assert_eq!(cached.refresh_token, "new-account-refresh");
    assert_eq!(cached.account_id.as_deref(), Some("new-account-id"));
}

/// Without an account change the refreshed bearer replaces the cached one.
#[tokio::test]
async fn openai_refresh_without_account_switch_updates_cache() {
    let credentials = Arc::new(RwLock::new(CodexCredentials {
        access_token: "same-account-access".to_string(),
        refresh_token: "same-account-refresh".to_string(),
        id_token: None,
        account_id: Some("same-account-id".to_string()),
        expires_at: Some(0),
    }));
    let refreshed = jcode_base::auth::oauth::OAuthTokens {
        access_token: "same-account-refreshed-access".to_string(),
        refresh_token: "same-account-rotated-refresh".to_string(),
        expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
        id_token: None,
        scopes: Vec::new(),
    };

    let bearer = super::openai_stream_runtime::commit_openai_refresh(
        &credentials,
        "same-account-refresh",
        refreshed,
    )
    .await;

    let cached = credentials.read().await;
    assert_eq!(bearer, "same-account-refreshed-access");
    assert_eq!(cached.access_token, "same-account-refreshed-access");
    assert_eq!(cached.refresh_token, "same-account-rotated-refresh");
    assert_eq!(cached.account_id.as_deref(), Some("same-account-id"));
}

fn seed_two_pinnable_openai_accounts(expires_at: i64) -> (String, String) {
    let account = |label: &str, access: &str, refresh: &str, email: &str| {
        let mut acc = stored_openai_account(label, access, refresh);
        acc.email = Some(email.to_string());
        acc.expires_at = Some(expires_at);
        acc
    };
    let otter = jcode_base::auth::codex::upsert_account(account(
        "openai-1",
        "otter-access",
        "otter-refresh",
        "otter@example.com",
    ))
    .unwrap();
    let fox = jcode_base::auth::codex::upsert_account(account(
        "openai-2",
        "fox-access",
        "fox-refresh",
        "fox@example.com",
    ))
    .unwrap();
    jcode_base::auth::codex::set_active_account(&otter).unwrap();
    jcode_base::auth::codex::set_active_account_override(None);
    (otter, fox)
}

/// Forks are separate sessions. Pinning one fork to another account must not
/// change the bearer the original session sends.
#[tokio::test]
async fn openai_fork_does_not_share_credential_cache() {
    let _lock = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "openai");
    let _api_key = EnvVarGuard::remove("OPENAI_API_KEY");
    jcode_base::auth::codex::set_active_account_override(None);
    let far = chrono::Utc::now().timestamp_millis() + 8 * 60 * 60 * 1000;
    let (_otter, fox) = seed_two_pinnable_openai_accounts(far);

    let session = openai_session_from_store();
    assert_eq!(
        session.resolve_access_token().await.unwrap(),
        "otter-access"
    );
    let forked = session.fork_concrete();

    // A refresh or account change in the fork rewrites the fork's cache only.
    *forked.credentials.write().await =
        jcode_base::auth::codex::load_credentials_for_account(&fox).unwrap();
    assert_eq!(
        session.credentials.read().await.access_token,
        "otter-access",
        "a fork must own its credential cache"
    );

    // Pinning the fork sends fox from the fork and otter from the session.
    forked
        .set_account_pin(
            AccountProviderKind::OpenAi,
            Some(jcode_base::auth::codex::pin_for_label(&fox).unwrap()),
        )
        .unwrap();
    assert_eq!(forked.resolve_access_token().await.unwrap(), "fox-access");
    assert_eq!(
        forked.resolved_account_label(AccountProviderKind::OpenAi),
        Some(fox.clone())
    );
    assert_eq!(session.account_pin(AccountProviderKind::OpenAi), None);
    assert_eq!(
        session.resolve_access_token().await.unwrap(),
        "otter-access"
    );
    assert_eq!(
        session
            .resolved_account_label(AccountProviderKind::OpenAi)
            .as_deref(),
        Some("openai-otter")
    );
}

/// A pinned session whose token needs a refresh writes the refreshed tokens to
/// the pinned account, never to the default account.
#[tokio::test]
async fn openai_refresh_writes_back_to_pinned_label_not_default() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _lock = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _runtime = EnvVarGuard::set("JCODE_RUNTIME_PROVIDER", "openai");
    let _api_key = EnvVarGuard::remove("OPENAI_API_KEY");
    jcode_base::auth::codex::set_active_account_override(None);
    // Both accounts are about to expire, so the next token read refreshes.
    let soon = chrono::Utc::now().timestamp_millis() + 60_000;
    let (otter, fox) = seed_two_pinnable_openai_accounts(soon);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/oauth/token", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 16 * 1024];
        let mut read = 0;
        loop {
            let n = socket.read(&mut buf[read..]).await.unwrap();
            read += n;
            let text = String::from_utf8_lossy(&buf[..read]).to_string();
            if let Some(pos) = text.find("\r\n\r\n") {
                let len = text[..pos]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().to_string())
                    })
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
                if read >= pos + 4 + len || n == 0 {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        let body =
            r#"{"access_token":"fox-refreshed","refresh_token":"fox-refresh-2","expires_in":3600}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&buf[..read]).to_string()
    });
    jcode_base::auth::oauth::set_token_url_override_for_tests(
        jcode_base::auth::oauth::TokenUrlProvider::OpenAi,
        Some(url),
    );

    let session = openai_session_from_store();
    session
        .set_account_pin(
            AccountProviderKind::OpenAi,
            Some(jcode_base::auth::codex::pin_for_label(&fox).unwrap()),
        )
        .unwrap();
    let token = session.resolve_access_token().await;
    jcode_base::auth::oauth::set_token_url_override_for_tests(
        jcode_base::auth::oauth::TokenUrlProvider::OpenAi,
        None,
    );
    assert_eq!(token.unwrap(), "fox-refreshed");
    let request = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("refresh must reach the token endpoint")
        .unwrap();
    assert!(request.contains("fox-refresh"), "{request}");

    let accounts = jcode_base::auth::codex::list_accounts().unwrap();
    let find = |label: &str| accounts.iter().find(|a| a.label == label).unwrap().clone();
    assert_eq!(find(&otter).access_token, "otter-access");
    assert_eq!(find(&fox).access_token, "fox-refreshed");
    assert_eq!(find(&fox).email.as_deref(), Some("fox@example.com"));
}
