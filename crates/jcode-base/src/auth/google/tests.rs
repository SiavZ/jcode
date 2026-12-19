// Purpose: Check service scopes, client binding, callback cancellation and atomic login persistence.
// Invariants: Preserve both active files on failure or cancellation and retain only services whose scopes were granted.
// Outbound module/file tree:
// crates/jcode-base/src/auth/google/tests.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/google/refresh.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: urlencoding [test]
use super::*;

fn synthetic_client(project: &str) -> GoogleCredentials {
    GoogleCredentials {
        client_id: format!("synthetic-{project}.apps.googleusercontent.com"),
        client_secret: format!("synthetic-{project}-secret"),
    }
}

fn synthetic_tokens(project: &str) -> GoogleTokens {
    GoogleTokens {
        access_token: format!("synthetic-{project}-access"),
        refresh_token: format!("synthetic-{project}-refresh"),
        expires_at: 4_102_444_800_000,
        tier: GmailAccessTier::Full,
        email: None,
        services: vec![GoogleService::Gmail],
        credentials: None,
    }
}

struct LoginFiles {
    _dir: tempfile::TempDir,
    client: std::path::PathBuf,
    tokens: std::path::PathBuf,
    original_client: Vec<u8>,
    original_tokens: Vec<u8>,
}

impl LoginFiles {
    fn new(bound: bool) -> Self {
        let dir = tempfile::TempDir::new().unwrap();
        let client = dir.path().join("google_credentials.json");
        let tokens = dir.path().join("google_oauth.json");
        let old_client = synthetic_client("old-project");
        let mut old_tokens = synthetic_tokens("old-project");
        if bound {
            old_tokens.credentials = Some(old_client.clone());
        }
        crate::storage::write_json_secret(&client, &old_client).unwrap();
        crate::storage::write_json_secret(&tokens, &old_tokens).unwrap();
        let original_client = std::fs::read(&client).unwrap();
        let original_tokens = std::fs::read(&tokens).unwrap();
        Self {
            _dir: dir,
            client,
            tokens,
            original_client,
            original_tokens,
        }
    }

    fn assert_unchanged(&self) {
        assert_eq!(std::fs::read(&self.client).unwrap(), self.original_client);
        assert_eq!(std::fs::read(&self.tokens).unwrap(), self.original_tokens);
        assert_eq!(
            load_credentials_from_paths(&self.client, &self.tokens).unwrap(),
            synthetic_client("old-project")
        );
    }
}

#[tokio::test]
async fn transactional_google_login_exchange_failure_preserves_active_files() {
    for bound in [false, true] {
        let files = LoginFiles::new(bound);
        let new_client = synthetic_client("other-project");
        // Fake transport: an OAuth denial or token-endpoint failure. No HTTP.
        let exchange = std::future::ready(Err(anyhow::anyhow!("synthetic access_denied")));
        let error = persist_login(&files.tokens, &new_client, exchange)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("access_denied"));
        files.assert_unchanged();
    }
}

#[tokio::test]
async fn transactional_google_login_cancel_preserves_active_files() {
    for bound in [false, true] {
        let files = LoginFiles::new(bound);
        let new_client = synthetic_client("other-project");
        {
            // Poll the real commit wrapper while a fake transport is waiting,
            // then drop it, exactly as task cancellation does.
            let exchange = std::future::pending::<Result<GoogleTokens>>();
            let login = persist_login(&files.tokens, &new_client, exchange);
            tokio::pin!(login);
            tokio::select! {
                biased;
                _ = &mut login => panic!("pending exchange completed"),
                _ = std::future::ready(()) => {}
            }
            files.assert_unchanged();
        }
        files.assert_unchanged();
    }
}

#[tokio::test]
async fn transactional_google_login_success_commits_matching_pair() {
    for bound in [false, true] {
        let files = LoginFiles::new(bound);
        let new_client = synthetic_client("other-project");
        let exchange = std::future::ready(Ok(synthetic_tokens("other-project")));
        let committed = persist_login(&files.tokens, &new_client, exchange)
            .await
            .unwrap();
        let stored: GoogleTokens = crate::storage::read_json(&files.tokens).unwrap();
        assert_eq!(stored.refresh_token, "synthetic-other-project-refresh");
        assert_eq!(stored.credentials.as_ref(), Some(&new_client));
        assert_eq!(committed.credentials.as_ref(), Some(&new_client));
        assert_eq!(
            load_credentials_from_paths(&files.client, &files.tokens).unwrap(),
            new_client
        );
        // The old separate client file need not change: the authoritative
        // matching pair is now in one atomically replaced secret file.
        assert_eq!(std::fs::read(&files.client).unwrap(), files.original_client);
        assert_eq!(
            credentials_for_tokens(&stored, &files.client).unwrap(),
            new_client
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&files.tokens)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }
}

#[test]
fn transactional_google_login_refresh_uses_bound_client_or_legacy_fallback() {
    let files = LoginFiles::new(false);
    let mut tokens = synthetic_tokens("other-project");
    assert_eq!(
        credentials_for_tokens(&tokens, &files.client).unwrap(),
        synthetic_client("old-project")
    );
    tokens.credentials = Some(synthetic_client("other-project"));
    assert_eq!(
        credentials_for_tokens(&tokens, &files.client).unwrap(),
        synthetic_client("other-project")
    );
    // A bound grant remains usable even if the legacy client file is gone.
    assert_eq!(
        credentials_for_tokens(&tokens, &files._dir.path().join("absent.json")).unwrap(),
        synthetic_client("other-project")
    );
}

#[test]
fn transactional_google_login_source_reports_bound_and_legacy_credentials() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    assert!(credential_source().is_none());
    let client = synthetic_client("source-project");
    let mut tokens = synthetic_tokens("source-project");
    tokens.credentials = Some(client.clone());
    save_tokens(&tokens).unwrap();
    let (source, detail) = credential_source().unwrap();
    assert_eq!(source, crate::auth::AuthCredentialSource::JcodeManagedFile);
    assert_eq!(detail, tokens_path().unwrap().display().to_string());
    assert!(!credentials_path().unwrap().exists());

    tokens.credentials = None;
    save_tokens(&tokens).unwrap();
    assert!(credential_source().is_none());
    save_credentials(&client).unwrap();
    let (source, detail) = credential_source().unwrap();
    assert_eq!(source, crate::auth::AuthCredentialSource::JcodeManagedFile);
    assert!(detail.contains(&credentials_path().unwrap().display().to_string()));
    assert!(detail.contains(&tokens_path().unwrap().display().to_string()));
}

#[test]
fn legacy_token_file_defaults_to_gmail_only() {
    let json =
        r#"{"access_token":"a","refresh_token":"r","expires_at":0,"tier":"full","email":null}"#;
    let tokens: GoogleTokens = serde_json::from_str(json).unwrap();
    assert_eq!(tokens.services, vec![GoogleService::Gmail]);
    assert!(!tokens.has_service(GoogleService::Calendar));
}

#[test]
fn parse_list_accepts_aliases_all_and_dedupes() {
    assert_eq!(
        GoogleService::parse_list("calendar, gmail,cal").unwrap(),
        vec![GoogleService::Gmail, GoogleService::Calendar]
    );
    assert_eq!(
        GoogleService::parse_list("all").unwrap(),
        GoogleService::ALL.to_vec()
    );
    assert!(GoogleService::parse_list("drive").is_err());
    assert!(GoogleService::parse_list(" , ").is_err());
}

#[test]
fn scopes_combine_gmail_tier_and_calendar() {
    let scopes = scopes_for(
        &[GoogleService::Calendar, GoogleService::Gmail],
        GmailAccessTier::ReadOnly,
    );
    assert_eq!(
        scopes,
        vec![
            SCOPE_READONLY,
            SCOPE_COMPOSE,
            SCOPE_CALENDAR_EVENTS,
            SCOPE_CALENDAR_LIST_READONLY
        ]
    );
    let calendar_only = scopes_for(&[GoogleService::Calendar], GmailAccessTier::Full);
    assert!(!calendar_only.iter().any(|s| s.contains("gmail")));
}

#[test]
fn auth_url_requests_selected_scopes() {
    let creds = GoogleCredentials {
        client_id: "id".into(),
        client_secret: "secret".into(),
    };
    let url = build_auth_url(
        &creds,
        &[GoogleService::Calendar],
        GmailAccessTier::Full,
        "http://127.0.0.1:1",
        "c",
        "s",
    );
    assert!(url.contains(&urlencoding::encode(SCOPE_CALENDAR_EVENTS).to_string()));
    assert!(!url.contains("gmail"));
    assert!(url.contains("include_granted_scopes=true"));
}

#[test]
fn granted_services_drops_services_whose_scopes_were_unticked() {
    let requested = [GoogleService::Gmail, GoogleService::Calendar];
    let only_gmail = GmailAccessTier::Full.scopes().join(" ");
    assert_eq!(
        granted_services(&requested, GmailAccessTier::Full, &only_gmail),
        vec![GoogleService::Gmail]
    );
    let all = scopes_for(&requested, GmailAccessTier::Full).join(" ");
    assert_eq!(
        granted_services(&requested, GmailAccessTier::Full, &all),
        requested.to_vec()
    );
}
