// Purpose: Test live-login validation at credential publication time.
// Invariants: Reject invalid, superseded or expired credentials without overwriting a valid login.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/oauth_credentials_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Purpose: Reject stale, expired and invalid Claude logins during live cache publication.

use super::*;

fn save(label: &str, token: &str, expires: i64, scopes: Vec<String>) -> String {
    auth::claude::upsert_account(auth::claude::AnthropicAccount {
        record_id: None,
        label: label.into(),
        access: token.into(),
        refresh: format!("{token}-refresh"),
        expires,
        email: None,
        subscription_type: None,
        scopes,
    })
    .unwrap()
}

fn response() -> oauth::OAuthTokens {
    oauth::OAuthTokens {
        access_token: "rotated".into(),
        refresh_token: "rotated-refresh".into(),
        expires_at: chrono::Utc::now().timestamp_millis() + 3_600_000,
        scopes: vec!["user:inference".into()],
        id_token: None,
    }
}

#[tokio::test]
async fn finished_refresh_rejects_removed_record_and_invalid_current_login() {
    let _sandbox = auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let future = chrono::Utc::now().timestamp_millis() + 3_600_000;
    let label = save("work", "original", future, vec!["user:inference".into()]);
    let source = ("original".into(), "original-refresh".into());
    let pin = AccountPinSlot::default();
    pin.set(Some(auth::claude::pin_for_label(&label).unwrap()));
    let cache = Arc::new(RwLock::new(None));
    auth::claude::remove_account(&label).unwrap();
    assert!(
        commit_claude_refresh(&cache, &pin, source.clone(), response())
            .await
            .is_err()
    );
    for (expires, scopes) in [
        (1, vec!["user:inference".into()]),
        (future, vec!["profile".into()]),
    ] {
        let current = save(&label, "replacement", expires, scopes);
        auth::claude::set_active_account(&current).unwrap();
        assert!(
            commit_claude_refresh(
                &cache,
                &AccountPinSlot::default(),
                source.clone(),
                response()
            )
            .await
            .is_err()
        );
        assert!(cache.read().await.is_none());
    }
    auth::claude::set_active_account_override(None);
}

#[tokio::test]
async fn cache_waiters_reload_current_tokens_and_revalidate_scopes() {
    let _sandbox = auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let future = chrono::Utc::now().timestamp_millis() + 3_600_000;
    let label = save("work", "original", future, vec!["user:inference".into()]);
    let cache = Arc::new(RwLock::new(Some(CachedCredentials {
        access_token: "original".into(),
        refresh_token: "original-refresh".into(),
        expires_at: future,
        source: ("original".into(), "original-refresh".into()),
    })));
    let guard = cache.write().await;
    let waiter = {
        let cache = Arc::clone(&cache);
        tokio::spawn(
            async move { resolve_oauth_access_token(&cache, &AccountPinSlot::default()).await },
        )
    };
    tokio::task::yield_now().await;
    save(&label, "replacement", future, vec!["user:inference".into()]);
    drop(guard);
    assert_eq!(waiter.await.unwrap().unwrap().0, "replacement");
    let mut store = auth::claude::load_auth_file().unwrap();
    store.anthropic_accounts[0].scopes = vec!["profile".into()];
    auth::claude::save_auth_file(&store).unwrap();
    assert!(
        resolve_oauth_access_token(&cache, &AccountPinSlot::default())
            .await
            .is_err()
    );
}
