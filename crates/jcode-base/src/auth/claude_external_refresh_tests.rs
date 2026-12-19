// Purpose: Exercise refresh, cancellation, competing generations and router export using a temporary Claude login.
// Invariants: Keep foreign bytes unchanged and exclude local rotation proofs from exported credentials.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_external_refresh_tests.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_external_selection_tests.rs
// ├── crates/jcode-base/src/auth/claude_intermediate_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_standalone_usage_tests.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/router_transfer.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: hex [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Purpose: Regress saved Claude source authority and refresh continuity.
use super::*;

#[path = "claude_external_selection_tests.rs"]
mod external_selection;

#[path = "claude_shared_grant_tests.rs"]
mod shared_grant;

#[path = "claude_standalone_usage_tests.rs"]
mod standalone_usage;

#[path = "claude_intermediate_grant_tests.rs"]
mod intermediate_grant;

#[tokio::test]
async fn cancelled_external_waiter_keeps_the_owned_flight_through_publication() {
    let fixture = ExternalFixture::new();
    let (selected, source) = fixture.source();
    let before = auth_bytes();
    let foreign = std::fs::read(&fixture.external).unwrap();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let captured = source.clone();
    let task = tokio::spawn(run_refresh_transaction(async move {
        let result = refresh_external_with(&selected.refresh_token, &captured, |_| async {
            started_tx.send(()).unwrap();
            release_rx.await.unwrap();
            Ok(fresh_rotation())
        })
        .await;
        done_tx.send(result.is_ok()).unwrap();
        result
    }));
    started_rx.await.unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    release_tx.send(()).unwrap();
    assert!(done_rx.await.unwrap());
    assert_eq!(source.reload().unwrap().access_token, "rotated-access");
    let reused = refresh_external_with("external-source-refresh", &source, |_| async {
        panic!("a cancelled waiter must not leave the original grant spendable")
    })
    .await
    .unwrap();
    assert_eq!(reused.access_token, "rotated-access");
    assert_eq!(auth_bytes(), before);
    assert_eq!(std::fs::read(&fixture.external).unwrap(), foreign);
}

#[tokio::test]
async fn external_refresh_rejects_an_empty_grant_before_exchange() {
    let fixture = ExternalFixture::new();
    let text = std::fs::read_to_string(&fixture.external).unwrap();
    std::fs::write(
        &fixture.external,
        text.replace("external-source-refresh", ""),
    )
    .unwrap();
    let (selected, source) = fixture.source();
    assert!(selected.refresh_token.is_empty());
    let before = auth_bytes();
    let error = refresh_external_with("", &source, |_| async {
        panic!("an empty grant must never reach the provider")
    })
    .await
    .unwrap_err();
    assert!(error.to_string().contains("No refresh token"));
    assert_eq!(auth_bytes(), before);
    assert!(!fixture.cache().exists());
}

#[tokio::test]
async fn access_only_source_does_not_block_its_saved_account_refresh() {
    let fixture = ExternalFixture::new();
    // Approved access-only copy of the saved "work" login (seeded access is "original-access").
    std::fs::write(
        &fixture.external,
        serde_json::json!({"claudeAiOauth": {
            "accessToken": "original-access", "refreshToken": "",
            "expiresAt": chrono::Utc::now().timestamp_millis() + 60_000,
            "scopes": ["user:inference"]
        }})
        .to_string(),
    )
    .unwrap();
    let foreign = std::fs::read(&fixture.external).unwrap();
    let calls = std::cell::Cell::new(0);
    let refreshed = refresh_claude_tokens_for_account_with("original-refresh", "work", |grant| {
        assert_eq!(grant, "original-refresh");
        calls.set(calls.get() + 1);
        async { Ok(fresh_rotation()) }
    })
    .await
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(refreshed.refresh_token, "rotated-refresh");
    assert_eq!(
        claude::load_credentials_for_account("work")
            .unwrap()
            .refresh_token,
        "rotated-refresh"
    );
    assert_eq!(std::fs::read(&fixture.external).unwrap(), foreign);
}

struct ExternalFixture {
    _env: [EnvGuard; 3],
    external: std::path::PathBuf,
    sandbox: crate::auth::test_sandbox::AuthTestSandbox,
}
impl ExternalFixture {
    fn new() -> Self {
        let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let config_dir = sandbox.root().join("claude-config");
        let config = EnvGuard::set("CLAUDE_CONFIG_DIR", Some(config_dir.as_os_str()));
        let trust = EnvGuard::set("JCODE_TRUSTED_EXTERNAL_AUTH_SOURCES", None);
        let native = EnvGuard::set("CLAUDE_CODE_OAUTH_TOKEN", None);
        seed();
        let mut saved = claude::load_auth_file().unwrap();
        saved.anthropic_accounts[0].expires = i64::MAX;
        claude::save_auth_file(&saved).unwrap();
        std::fs::create_dir_all(&config_dir).unwrap();
        let external = config_dir.join(".credentials.json");
        std::fs::write(
            &external,
            serde_json::json!({"claudeAiOauth": {
                "accessToken": "external-source-access", "refreshToken": "external-source-refresh",
                "expiresAt": chrono::Utc::now().timestamp_millis() + 60_000,
                "scopes": ["user:inference"]
            }})
            .to_string(),
        )
        .unwrap();
        crate::config::Config::allow_external_auth_source_for_path(
            claude::CLAUDE_CODE_AUTH_SOURCE_ID,
            &external,
        )
        .unwrap();
        Self {
            _env: [config, trust, native],
            external,
            sandbox,
        }
    }
    fn source(
        &self,
    ) -> (
        claude::ClaudeCredentials,
        claude::ExternalClaudeRefreshSource,
    ) {
        let (credentials, source) = claude::load_credentials_with_source().unwrap();
        let claude::ClaudeRefreshSource::External(source) = source else {
            panic!("external fixture selected saved credentials")
        };
        (credentials, source)
    }
    fn cache(&self) -> std::path::PathBuf {
        self.sandbox.root().join("claude-external-refresh.json")
    }
}
fn fresh_rotation() -> OAuthTokens {
    let mut tokens = rotated();
    tokens.expires_at = chrono::Utc::now().timestamp_millis() + 3_600_000;
    tokens
}

#[tokio::test]
async fn approved_external_refresh_keeps_source_and_saved_login() {
    let fixture = ExternalFixture::new();
    let external = &fixture.external;
    let selected = claude::load_credentials().unwrap();
    assert_eq!(selected.refresh_token, "external-source-refresh");
    let before = auth_bytes();
    let external_before = std::fs::read(external).unwrap();
    let mut polled = false;
    let refreshed = refresh_selected_with(&selected.refresh_token, |token| {
        let polled = &mut polled;
        async move {
            *polled = true;
            assert_eq!(token, "external-source-refresh");
            let mut tokens = rotated();
            tokens.expires_at = chrono::Utc::now().timestamp_millis() + 3_600_000;
            Ok(tokens)
        }
    })
    .await
    .unwrap();
    assert!(
        polled,
        "the selected external login must reach its own refresh request"
    );
    assert_eq!(refreshed.access_token, "rotated-access");
    assert_eq!(auth_bytes(), before);
    assert_eq!(std::fs::read(external).unwrap(), external_before);
    assert_eq!(
        claude::load_credentials().unwrap().access_token,
        "rotated-access"
    );
}

#[tokio::test]
async fn external_refresh_refuses_changed_source_consent_and_competing_generation() {
    for change in ["revoke", "replace", "remove", "path", "generation"] {
        let fixture = ExternalFixture::new();
        let (selected, source) = fixture.source();
        let auth_before = auth_bytes();
        let mut stored_after_change = None;
        let result = refresh_external_with(&selected.refresh_token, &source, |_| async {
            match change {
                "revoke" => crate::config::Config::revoke_external_auth_source_for_path(
                    claude::CLAUDE_CODE_AUTH_SOURCE_ID,
                    &fixture.external,
                )
                .unwrap(),
                "replace" => {
                    let text = std::fs::read_to_string(&fixture.external).unwrap();
                    std::fs::write(
                        &fixture.external,
                        text.replace("external-source-refresh", "different-refresh"),
                    )
                    .unwrap();
                }
                "remove" => std::fs::remove_file(&fixture.external).unwrap(),
                "path" => {
                    let other = fixture.sandbox.root().join("another-source");
                    std::fs::create_dir_all(&other).unwrap();
                    std::fs::copy(&fixture.external, other.join(".credentials.json")).unwrap();
                    crate::config::Config::allow_external_auth_source_for_path(
                        claude::CLAUDE_CODE_AUTH_SOURCE_ID,
                        &other.join(".credentials.json"),
                    )
                    .unwrap();
                    crate::env::set_var("CLAUDE_CONFIG_DIR", &other);
                }
                "generation" => source.commit(&selected, &fresh_rotation()).unwrap(),
                _ => unreachable!(),
            }
            stored_after_change = std::fs::read(fixture.cache()).ok();
            let mut stale = fresh_rotation();
            stale.access_token = "stale-response-access".into();
            stale.refresh_token = "stale-response-refresh".into();
            Ok(stale)
        })
        .await;
        let error = result.unwrap_err().to_string();
        assert!(!error.contains(&selected.refresh_token), "{change}");
        assert_eq!(
            std::fs::read(fixture.cache()).ok(),
            stored_after_change,
            "{change}"
        );
        assert_eq!(auth_bytes(), auth_before, "{change}");
    }
}

#[tokio::test]
async fn external_refresh_checks_approval_rejection_and_cancellation_before_publication() {
    for change in ["revoke-before", "rejected", "error", "cancel"] {
        let fixture = ExternalFixture::new();
        let (selected, source) = fixture.source();
        let auth_before = auth_bytes();
        let foreign_before = std::fs::read(&fixture.external).unwrap();
        if change == "revoke-before" {
            crate::config::Config::revoke_external_auth_source_for_path(
                claude::CLAUDE_CODE_AUTH_SOURCE_ID,
                &fixture.external,
            )
            .unwrap();
        }
        if change == "rejected" {
            let rejected: Result<OAuthTokens> = Err(anyhow::anyhow!("invalid_grant"));
            crate::auth::refresh_state::record_refresh_outcome(
                "claude",
                &selected.refresh_token,
                &rejected,
            );
        }
        let polled = std::cell::Cell::new(false);
        let result = if change == "cancel" {
            let mut pending = Box::pin(refresh_external_with(
                &selected.refresh_token,
                &source,
                |_| async {
                    polled.set(true);
                    std::future::pending::<Result<OAuthTokens>>().await
                },
            ));
            assert!(futures::poll!(&mut pending).is_pending());
            drop(pending);
            None
        } else {
            Some(
                refresh_external_with(&selected.refresh_token, &source, |_| async {
                    polled.set(true);
                    Err(anyhow::anyhow!(
                        "invalid_grant {} {}",
                        selected.access_token,
                        selected.refresh_token
                    ))
                })
                .await,
            )
        };
        if let Some(result) = result {
            let error = result.unwrap_err().to_string();
            assert!(!error.contains(&selected.access_token));
            assert!(!error.contains(&selected.refresh_token));
        }
        assert_eq!(
            polled.get(),
            matches!(change, "cancel" | "error"),
            "{change}"
        );
        assert!(!fixture.cache().exists());
        assert_eq!(auth_bytes(), auth_before);
        assert_eq!(std::fs::read(&fixture.external).unwrap(), foreign_before);
    }
}

#[tokio::test]
async fn external_rotation_is_reused_and_excluded_from_actual_router_export() {
    let fixture = ExternalFixture::new();
    let (selected, source) = fixture.source();
    let auth_before = auth_bytes();
    let foreign_before = std::fs::read(&fixture.external).unwrap();
    let mut sentinel = fresh_rotation();
    sentinel.access_token = "private-external-rotation-sentinel-access".into();
    sentinel.refresh_token = "private-external-rotation-sentinel-refresh".into();
    refresh_external_with(&selected.refresh_token, &source, |_| async {
        Ok(sentinel.clone())
    })
    .await
    .unwrap();
    let reused = refresh_external_with(&selected.refresh_token, &source, |_| async {
        panic!("a verified successor must not refresh the spent original token")
    })
    .await
    .unwrap();
    assert_eq!(reused.access_token, sentinel.access_token);
    assert_eq!(
        claude::load_credentials().unwrap().refresh_token,
        sentinel.refresh_token
    );
    let cache_before = std::fs::read(fixture.cache()).unwrap();
    assert!(String::from_utf8_lossy(&cache_before).contains(&sentinel.access_token));
    std::fs::write(
        fixture.sandbox.root().join("account-pool.json"),
        r#"{"members":["claude:work"]}"#,
    )
    .unwrap();
    let exported = crate::auth::router_transfer::export_at(
        fixture.sandbox.root(),
        &fixture.sandbox.config_dir(),
        &std::collections::BTreeSet::new(),
    )
    .unwrap();
    assert!(
        exported
            .names()
            .iter()
            .any(|name| name == "account-pool.json")
    );
    assert!(
        !exported
            .names()
            .iter()
            .any(|name| name == "claude-external-refresh.json")
    );
    let body: serde_json::Value = serde_json::from_slice(exported.as_bytes()).unwrap();
    for file in body["files"].as_array().unwrap() {
        let data = hex::decode(file["data"].as_str().unwrap()).unwrap();
        let text = String::from_utf8(data).unwrap();
        assert!(!text.contains(&sentinel.access_token));
        assert!(!text.contains(&sentinel.refresh_token));
    }
    assert_eq!(std::fs::read(fixture.cache()).unwrap(), cache_before);
    assert_eq!(auth_bytes(), auth_before);
    assert_eq!(std::fs::read(&fixture.external).unwrap(), foreign_before);
}

#[path = "claude_external_refresh_part_1_tests.rs"]
mod part_1;
