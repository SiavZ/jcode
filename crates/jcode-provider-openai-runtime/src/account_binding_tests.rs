// Purpose: Exercise workspace selection and credential replacement with isolated saved accounts.
// Invariants: Disambiguate by record identity and verify that an API-key request ignores a deleted OAuth pin.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests/catalog_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/http_recovery.rs
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests/catalog_binding.rs
// └── crates/jcode-provider-openai-runtime/src/lib.rs

use super::*;

#[tokio::test]
async fn same_email_workspace_pin_sends_its_own_bearer_and_account_header() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _lock = jcode_base::storage::lock_test_env();
    let _sandbox = AccountSandbox::new();
    let personal = save_account(
        "personal",
        "personal-access",
        "personal-refresh",
        "personal-id",
    );
    let work = save_account("work", "work-access", "work-refresh", "work-id");
    for label in [&personal, &work] {
        jcode_base::auth::codex::update_account_profile(label, Some("same@example.com".into()))
            .unwrap();
    }
    jcode_base::auth::codex::set_active_account(&personal).unwrap();
    let provider =
        OpenAIProvider::new(jcode_base::auth::codex::load_credentials_for_account(&work).unwrap());
    provider.set_oauth_account(Some(&work)).unwrap();
    provider
        .set_credential_mode(OpenAICredentialMode::OAuth)
        .unwrap();
    let pin = jcode_base::auth::codex::pin_for_label(&work).unwrap();
    // Refresh and email changes must not change a workspace's identity.
    jcode_base::auth::codex::update_account_tokens(
        &work,
        "work-rotated",
        "work-refresh-rotated",
        None,
        Some("work-id".into()),
        Some(chrono::Utc::now().timestamp_millis() + 3_600_000),
    )
    .unwrap();
    jcode_base::auth::codex::update_account_profile(&work, Some("same@example.com".into()))
        .unwrap();
    assert_eq!(
        jcode_base::auth::codex::resolve_pin(&pin).as_deref(),
        Some(work.as_str())
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/responses", listener.local_addr().unwrap());
    jcode_base::env::set_var("JCODE_TEST_OPENAI_RESPONSES_URL", &url);
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        loop {
            let mut chunk = [0; 4096];
            let n = socket.read(&mut chunk).await.unwrap();
            assert_ne!(n, 0);
            bytes.extend_from_slice(&chunk[..n]);
            if bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 14\r\nConnection: close\r\n\r\ndata: [DONE]\n\n").await.unwrap();
        String::from_utf8(bytes).unwrap().to_ascii_lowercase()
    });
    let (tx, mut rx) = mpsc::channel(64);
    let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        openai_stream_runtime::stream_response(
            reqwest::Client::builder().no_proxy().build().unwrap(),
            Arc::clone(&provider.credentials),
            provider.account_pin.clone(),
            &serde_json::json!({"model":"gpt-5.4", "input":[], "stream":true}),
            "test".into(),
            tx,
        ),
    )
    .await
    .expect("local request must finish");
    let request = server.await.unwrap();
    assert!(
        request.contains("authorization: bearer work-rotated\r\n"),
        "{request}"
    );
    assert!(
        request.contains("chatgpt-account-id: work-id\r\n"),
        "{request}"
    );
    assert!(!request.contains("personal-access"));
    jcode_base::auth::codex::update_account_profile(&work, Some("renamed@example.com".into()))
        .unwrap();
    assert_eq!(
        jcode_base::auth::codex::resolve_pin(&pin).as_deref(),
        Some(work.as_str())
    );
    // Pin removal must never retarget this workspace to the same-email account.
    jcode_base::auth::codex::remove_account(&work).unwrap();
    assert_eq!(jcode_base::auth::codex::resolve_pin(&pin), None);
    let _ = result; // The assertion is the actual HTTP request, not SSE output.
    drain.await.unwrap();
}

#[tokio::test]
async fn api_key_request_ignores_deleted_oauth_pin() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let _lock = jcode_base::storage::lock_test_env();
    let _sandbox = AccountSandbox::new();
    let label = save_account("work", "oauth-fixture", "refresh-fixture", "work-id");
    let provider =
        OpenAIProvider::new(jcode_base::auth::codex::load_credentials_for_account(&label).unwrap());
    provider.set_oauth_account(Some(&label)).unwrap();
    jcode_base::env::set_var("OPENAI_API_KEY", "sk-fixture-explicit-api");
    provider
        .set_credential_mode(OpenAICredentialMode::ApiKey)
        .unwrap();
    jcode_base::auth::codex::remove_account(&label).unwrap();
    assert!(
        provider.account_pin.get().is_some(),
        "mode changes preserve the OAuth pin"
    );
    assert_eq!(
        openai_stream_runtime::openai_access_token(&provider.credentials, &provider.account_pin)
            .await
            .unwrap(),
        "sk-fixture-explicit-api"
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    jcode_base::env::set_var(
        "JCODE_TEST_OPENAI_RESPONSES_URL",
        format!("http://{}/responses", listener.local_addr().unwrap()),
    );
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.windows(4).any(|w| w == b"\r\n\r\n") {
            let mut chunk = [0; 4096];
            let n = socket.read(&mut chunk).await.unwrap();
            assert_ne!(n, 0);
            bytes.extend_from_slice(&chunk[..n]);
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 14\r\nConnection: close\r\n\r\ndata: [DONE]\n\n").await.unwrap();
        String::from_utf8(bytes).unwrap().to_ascii_lowercase()
    });
    let (tx, mut rx) = mpsc::channel(64);
    let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        openai_stream_runtime::stream_response(
            reqwest::Client::builder().no_proxy().build().unwrap(),
            Arc::clone(&provider.credentials),
            provider.account_pin.clone(),
            &serde_json::json!({"model":"gpt-5.4", "input":[], "stream":true}),
            "test".into(),
            tx,
        ),
    )
    .await
    .expect("local API-key request must finish");
    let request = tokio::time::timeout(std::time::Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
    assert!(request.contains("authorization: bearer sk-fixture-explicit-api\r\n"));
    assert!(!request.contains("chatgpt-account-id:"));
    assert!(!request.contains("oauth-fixture"));
    drain.await.unwrap();
}

struct AccountSandbox {
    _home: tempfile::TempDir,
    previous_home: Option<std::ffi::OsString>,
    previous_runtime: Option<std::ffi::OsString>,
    previous_url: Option<std::ffi::OsString>,
    previous_api_key: Option<std::ffi::OsString>,
    previous_account: Option<String>,
}

impl AccountSandbox {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let previous_home = jcode_env::var_os("JCODE_HOME");
        let previous_runtime = jcode_env::var_os("JCODE_RUNTIME_PROVIDER");
        let previous_url = jcode_env::var_os("JCODE_TEST_OPENAI_RESPONSES_URL");
        let previous_api_key = jcode_env::var_os("OPENAI_API_KEY");
        let previous_account = jcode_base::auth::codex::get_active_account_override();
        jcode_base::env::set_var("JCODE_HOME", home.path());
        jcode_base::env::set_var("JCODE_RUNTIME_PROVIDER", "openai-oauth");
        jcode_base::auth::codex::set_active_account_override(None);
        Self {
            _home: home,
            previous_home,
            previous_runtime,
            previous_url,
            previous_api_key,
            previous_account,
        }
    }
}

impl Drop for AccountSandbox {
    fn drop(&mut self) {
        jcode_base::auth::codex::set_active_account_override(self.previous_account.take());
        for (key, value) in [
            ("OPENAI_API_KEY", self.previous_api_key.take()),
            ("JCODE_HOME", self.previous_home.take()),
            ("JCODE_RUNTIME_PROVIDER", self.previous_runtime.take()),
            ("JCODE_TEST_OPENAI_RESPONSES_URL", self.previous_url.take()),
        ] {
            match value {
                Some(value) => jcode_base::env::set_var(key, value),
                None => jcode_base::env::remove_var(key),
            }
        }
    }
}

#[tokio::test]
async fn legacy_email_workspace_pin_is_unique_or_fails_closed() {
    let _lock = jcode_base::storage::lock_test_env();
    let _sandbox = AccountSandbox::new();
    let first = save_account("first", "first-token", "first-refresh", "first-id");
    jcode_base::auth::codex::update_account_profile(&first, Some("same@example.com".into()))
        .unwrap();
    let legacy = jcode_base::auth::AccountPin::new(&first, Some("same@example.com".into()));
    assert_eq!(
        jcode_base::auth::codex::resolve_pin(&legacy).as_deref(),
        Some(first.as_str())
    );
    let second = save_account("second", "second-token", "second-refresh", "second-id");
    jcode_base::auth::codex::update_account_profile(&second, Some("SAME@example.com".into()))
        .unwrap();
    assert_eq!(jcode_base::auth::codex::resolve_pin(&legacy), None);
    let provider =
        OpenAIProvider::new(jcode_base::auth::codex::load_credentials_for_account(&first).unwrap());
    provider.account_pin.set(Some(legacy.clone()));
    assert!(
        openai_access_token(&provider.credentials, &provider.account_pin)
            .await
            .is_err()
    );
    assert_eq!(provider.account_pin.get(), Some(legacy));
    let stable = jcode_base::auth::codex::pin_for_label(&second).unwrap();
    assert_eq!(stable.identity.as_deref(), Some("id:second-id"));
    jcode_base::auth::codex::remove_account(&first).unwrap();
    let relabeled = jcode_base::auth::codex::resolve_pin(&stable).unwrap();
    assert_eq!(
        jcode_base::auth::codex::load_credentials_for_account(&relabeled)
            .unwrap()
            .account_id
            .as_deref(),
        Some("second-id")
    );
}

fn save_account(label: &str, token: &str, refresh: &str, identity: &str) -> String {
    jcode_base::auth::codex::upsert_account(jcode_base::auth::codex::OpenAiAccount {
        record_id: None,
        label: label.into(),
        access_token: token.into(),
        refresh_token: refresh.into(),
        expires_at: Some(chrono::Utc::now().timestamp_millis() + 3_600_000),
        id_token: None,
        account_id: Some(identity.into()),
        email: None,
    })
    .unwrap()
}

#[tokio::test]
async fn rejected_refresh_preserves_access_only_until_actual_expiry() {
    let _lock = jcode_base::storage::lock_test_env();
    let _sandbox = AccountSandbox::new();
    let label = save_account("short-lived", "live", "used", "account");
    jcode_base::auth::refresh_state::record_permanent_rejection(
        "openai",
        "used",
        "refresh_token_reused",
    )
    .unwrap();
    let provider =
        OpenAIProvider::new(jcode_base::auth::codex::load_credentials_for_account(&label).unwrap());
    let near_expiry = chrono::Utc::now().timestamp_millis() + 60_000;
    for expiry in [near_expiry, 1] {
        jcode_base::auth::codex::update_account_tokens(
            &label,
            "live",
            "used",
            None,
            None,
            Some(expiry),
        )
        .unwrap();
        let result = openai_access_token(&provider.credentials, &provider.account_pin).await;
        if expiry == near_expiry {
            assert_eq!(result.unwrap(), "live");
        } else {
            assert!(result.unwrap_err().to_string().contains("/login openai"));
        }
    }
}

#[tokio::test]
async fn cloud_import_replaces_live_daemon_cached_bearer() {
    let _lock = jcode_base::storage::lock_test_env();
    let _sandbox = AccountSandbox::new();
    let label = save_account("cloud-account", "old-access", "old-refresh", "same-id");
    let provider =
        OpenAIProvider::new(jcode_base::auth::codex::load_credentials_for_account(&label).unwrap());
    provider.set_oauth_account(Some(&label)).unwrap();
    jcode_base::auth::codex::update_account_tokens(
        &label,
        "imported-access",
        "imported-refresh",
        None,
        Some("same-id".into()),
        Some(chrono::Utc::now().timestamp_millis() + 3_600_000),
    )
    .unwrap();
    let token = openai_access_token(&provider.credentials, &provider.account_pin)
        .await
        .unwrap();
    assert_eq!(token, "imported-access");
    assert_eq!(
        provider.credentials.read().await.refresh_token,
        "imported-refresh"
    );
}

include!("account_binding_tests/catalog_binding.rs");
