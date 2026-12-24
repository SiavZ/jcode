// Purpose: Check that a failed Google login keeps the old client and tokens.
// Invariants: Each test uses a temporary home and synthetic credentials.
// Outbound module/file tree:
// src/cli/login/google/transactional_tests.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── src/cli/login/google.rs
use super::*;

const CLIENT_JSON: &str = r#"{"installed":{"client_id":"synthetic-other-project.apps.googleusercontent.com","client_secret":"synthetic-other-secret","project_id":"synthetic-other-project","redirect_uris":["http://localhost"]}}"#;
const OLD_TOKENS: &str = r#"{"access_token":"synthetic-old-access","refresh_token":"synthetic-old-refresh","expires_at":4102444800000,"tier":"full","email":null}"#;

struct TestHome(Option<std::ffi::OsString>);

impl TestHome {
    fn new(path: &Path) -> Self {
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", path);
        Self(previous)
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        match self.0.take() {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
    }
}

fn seed_old_login(home: &Path) -> (PathBuf, Vec<u8>, PathBuf, Vec<u8>) {
    let client = home.join("google_credentials.json");
    let tokens = home.join("google_oauth.json");
    std::fs::write(
        &client,
        r#"{"client_id":"synthetic-old-project","client_secret":"synthetic-old-secret"}"#,
    )
    .unwrap();
    std::fs::write(&tokens, OLD_TOKENS).unwrap();
    let client_bytes = std::fs::read(&client).unwrap();
    let token_bytes = std::fs::read(&tokens).unwrap();
    (client, client_bytes, tokens, token_bytes)
}

#[test]
fn transactional_google_login_auto_discovery_only_stages_other_project() {
    let temp = tempfile::TempDir::new().unwrap();
    let (client, old_client, tokens, old_tokens) = seed_old_login(temp.path());
    let downloads = temp.path().join("Downloads");
    std::fs::create_dir(&downloads).unwrap();
    std::fs::write(downloads.join("client_secret_other.json"), CLIENT_JSON).unwrap();
    let staged = read_google_client_json("auto", &[downloads]).unwrap();
    assert_eq!(
        staged.project_id.as_deref(),
        Some("synthetic-other-project")
    );
    assert_eq!(
        staged.credentials.client_id,
        "synthetic-other-project.apps.googleusercontent.com"
    );
    assert_eq!(std::fs::read(client).unwrap(), old_client);
    assert_eq!(std::fs::read(tokens).unwrap(), old_tokens);
}

#[tokio::test]
async fn transactional_google_login_scriptable_failure_and_cancel_preserve_active_files() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = TestHome::new(temp.path());
    let (client, old_client, tokens, old_tokens) = seed_old_login(temp.path());
    let imported = temp.path().join("client_secret_other.json");
    std::fs::write(&imported, CLIENT_JSON).unwrap();
    let provider = crate::provider_catalog::resolve_login_provider("google").unwrap();
    let begin = LoginOptions {
        google_client_json: Some(imported.display().to_string()),
        google_services: Some(vec![GoogleService::Gmail]),
        print_auth_url: true,
        flow_id: Some("synthetic-google-transaction".into()),
        no_browser: true,
        json: true,
        ..LoginOptions::default()
    };
    run_login_provider(provider, None, begin.clone())
        .await
        .unwrap();
    let pending = pending_login_path("google", begin.flow_id.as_deref()).unwrap();
    let pending_bytes = std::fs::read(&pending).unwrap();
    let PendingScriptableLogin::Google { credentials, .. } =
        load_pending_login(&pending, "google").unwrap()
    else {
        panic!("expected Google pending flow");
    };
    assert_eq!(
        credentials.unwrap().client_id,
        "synthetic-other-project.apps.googleusercontent.com"
    );
    assert_eq!(std::fs::read(&client).unwrap(), old_client);
    assert_eq!(std::fs::read(&tokens).unwrap(), old_tokens);

    // State validation rejects this synthetic callback before any HTTP.
    let complete = LoginOptions {
        callback_url: Some("http://127.0.0.1/?code=synthetic&state=wrong-state".into()),
        flow_id: begin.flow_id.clone(),
        no_browser: true,
        json: true,
        ..LoginOptions::default()
    };
    let error = run_login_provider(provider, None, complete)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("state mismatch"));
    assert_eq!(std::fs::read(&pending).unwrap(), pending_bytes);
    assert_eq!(std::fs::read(&client).unwrap(), old_client);
    assert_eq!(std::fs::read(&tokens).unwrap(), old_tokens);

    let cancel = LoginOptions {
        cancel: true,
        flow_id: begin.flow_id,
        json: true,
        ..LoginOptions::default()
    };
    run_login_provider(provider, None, cancel).await.unwrap();
    assert!(!pending.exists());
    assert_eq!(std::fs::read(&client).unwrap(), old_client);
    assert_eq!(std::fs::read(&tokens).unwrap(), old_tokens);
}

#[tokio::test]
async fn transactional_google_login_mock_callback_failure_then_success_commits_pair() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = TestHome::new(temp.path());
    let (client_path, old_client, token_path, _) = seed_old_login(temp.path());
    let mut previous: auth::google::GoogleTokens = serde_json::from_str(OLD_TOKENS).unwrap();
    previous.credentials = Some(GoogleCredentials {
        client_id: "synthetic-bound-old-project".into(),
        client_secret: "synthetic-bound-old-secret".into(),
    });
    auth::google::save_tokens(&previous).unwrap();
    let old_tokens = std::fs::read(&token_path).unwrap();
    let imported = temp.path().join("client_secret_other.json");
    std::fs::write(&imported, CLIENT_JSON).unwrap();
    let provider = crate::provider_catalog::resolve_login_provider("google").unwrap();
    let begin = LoginOptions {
        google_client_json: Some(imported.display().to_string()),
        google_services: Some(vec![GoogleService::Gmail]),
        print_auth_url: true,
        flow_id: Some("synthetic-google-callback".into()),
        no_browser: true,
        json: true,
        ..LoginOptions::default()
    };
    run_login_provider(provider, None, begin.clone())
        .await
        .unwrap();
    let path = pending_login_path("google", begin.flow_id.as_deref()).unwrap();
    let PendingScriptableLogin::Google {
        state, credentials, ..
    } = load_pending_login(&path, "google").unwrap()
    else {
        panic!("expected Google pending flow");
    };
    let selected = credentials.unwrap();
    assert_eq!(
        selected.client_id,
        "synthetic-other-project.apps.googleusercontent.com"
    );
    assert_eq!(std::fs::read(&client_path).unwrap(), old_client);
    assert_eq!(std::fs::read(&token_path).unwrap(), old_tokens);
    let complete = LoginOptions {
        flow_id: begin.flow_id,
        json: true,
        ..LoginOptions::default()
    };
    let callback = format!("http://127.0.0.1/?code=synthetic-code&state={state}");
    let error = auth::google::with_test_token_exchange(
        selected.clone(),
        Err("synthetic endpoint failure".into()),
        complete_scriptable_google_login(
            "google",
            &complete,
            ProvidedAuthInput::CallbackUrl(callback.clone()),
        ),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("synthetic endpoint failure"));
    assert!(path.exists());
    assert_eq!(std::fs::read(&client_path).unwrap(), old_client);
    assert_eq!(std::fs::read(&token_path).unwrap(), old_tokens);

    let mut replacement: auth::google::GoogleTokens = serde_json::from_str(OLD_TOKENS).unwrap();
    replacement.access_token = "synthetic-new-access".into();
    replacement.refresh_token = "synthetic-new-refresh".into();
    let result = auth::google::with_test_token_exchange(
        selected.clone(),
        Ok(replacement),
        complete_scriptable_google_login(
            "google",
            &complete,
            ProvidedAuthInput::CallbackUrl(callback),
        ),
    )
    .await
    .unwrap();
    assert_eq!(result, LoginFlowOutcome::Completed);
    assert!(!path.exists());
    let stored = auth::google::load_tokens().unwrap();
    assert_eq!(stored.refresh_token, "synthetic-new-refresh");
    assert_eq!(stored.credentials.as_ref(), Some(&selected));
    assert_eq!(auth::google::load_credentials().unwrap(), selected);
    assert_eq!(std::fs::read(&client_path).unwrap(), old_client);
}

#[test]
fn transactional_google_login_legacy_pending_client_defaults_to_none() {
    let pending: PendingScriptableLogin = serde_json::from_str(
        r#"{"provider":"google","verifier":"synthetic","state":"synthetic","redirect_uri":"http://127.0.0.1:8456","tier":"full"}"#,
    )
    .unwrap();
    assert!(matches!(
        pending,
        PendingScriptableLogin::Google {
            credentials: None,
            ..
        }
    ));
}
