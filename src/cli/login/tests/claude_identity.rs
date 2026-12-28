// Purpose: Log in to Claude under the name of a saved account and check whose email and plan are saved.
// Invariants: The endpoints are local stubs, and no saved login has a new token beside the old email.
// Outbound module/file tree:
// src/cli/login/tests/claude_identity.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── src/cli/login/tests.rs
use super::*;
use auth::oauth::{TokenUrlProvider, set_token_url_override_for_tests};
use std::io::{BufRead, Read, Write};

const FIRST: &str = "first@example.invalid";
const SECOND: &str = "second@example.invalid";

/// Answers one token exchange and one profile request with `profile`. Returns
/// whether the new token was saved beside the old email when the profile was asked.
fn endpoints(profile: (u16, String), saved: PathBuf) -> std::thread::JoinHandle<bool> {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    for (endpoint, path) in [
        (TokenUrlProvider::Claude, "token"),
        (TokenUrlProvider::ClaudeProfile, "profile"),
    ] {
        set_token_url_override_for_tests(endpoint, Some(format!("{url}/{path}")));
    }
    std::thread::spawn(move || {
        let mut mixed = false;
        for _ in 0..2 {
            let (mut socket, _) = server.accept().unwrap();
            let mut reader = std::io::BufReader::new(&socket);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let (status, body) = if request.contains("/profile") {
                let saved = std::fs::read_to_string(&saved).unwrap();
                let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
                let account = &saved["anthropic_accounts"][0];
                mixed = account["access"] == "fixture-second" && account["email"] == FIRST;
                profile.clone()
            } else {
                let tokens = serde_json::json!({"access_token": "fixture-second",
                    "refresh_token": "fixture-refresh-second", "expires_in": 3600,
                    "scope": "user:inference"});
                (200, tokens.to_string())
            };
            write!(socket, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
        mixed
    })
}

/// A login says who signed in only through its profile. When that fails or names
/// nobody, the email and plan saved under the name before are not taken over.
#[tokio::test]
async fn a_new_claude_login_never_takes_over_the_saved_email_or_plan() {
    let profile = |account, plan| serde_json::json!({"account": account, "organization": {"subscription_type": plan}});
    let mut wrong = Vec::new();
    for (answer, email, plan) in [
        (
            (
                200,
                profile(serde_json::json!({"email": FIRST}), "pro").to_string(),
            ),
            Some(FIRST),
            Some("pro"),
        ),
        (
            (
                200,
                profile(serde_json::json!({"email": SECOND}), "pro").to_string(),
            ),
            Some(SECOND),
            Some("pro"),
        ),
        ((200, "{\"account\": {}}".to_string()), None, None),
        ((500, "{}".to_string()), None, None),
    ] {
        for scriptable in [false, true] {
            let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            std::fs::write(sandbox.root().join("no_telemetry"), "").unwrap();
            let label = auth::claude::upsert_account(auth::claude::AnthropicAccount {
                record_id: None,
                label: "claude-otter".into(),
                access: "fixture-first".into(),
                refresh: "fixture-refresh-first".into(),
                expires: 1,
                email: Some(FIRST.into()),
                subscription_type: Some("max_20x".into()),
                scopes: vec!["user:inference".into()],
            })
            .unwrap();
            let before = auth::claude::pin_for_label(&label).unwrap();
            let server = endpoints(answer.clone(), auth::claude::jcode_path().unwrap());
            if scriptable {
                let pending = PendingScriptableLoginRecord {
                    expires_at_ms: current_time_ms() + 60_000,
                    login: PendingScriptableLogin::Claude {
                        account_label: label.clone(),
                        verifier: "verifier".into(),
                        redirect_uri: auth::oauth::claude::REDIRECT_URI.into(),
                    },
                };
                let path = pending_login_path("claude", None).unwrap();
                crate::storage::write_json_secret(&path, &pending).unwrap();
                let provider = crate::provider_catalog::resolve_login_provider("claude").unwrap();
                let options = LoginOptions {
                    auth_code: Some("fixture-code".into()),
                    ..LoginOptions::default()
                };
                run_scriptable_login_provider(provider, None, &options)
                    .await
                    .unwrap();
            } else {
                crate::env::set_var("JCODE_CLAUDE_AUTH_CODE", "fixture-code");
                let done = login_claude_flow(Some(&label), true).await;
                crate::env::remove_var("JCODE_CLAUDE_AUTH_CODE");
                done.unwrap();
            }
            let mixed = server.join().unwrap();
            for endpoint in [TokenUrlProvider::Claude, TokenUrlProvider::ClaudeProfile] {
                set_token_url_override_for_tests(endpoint, None);
            }
            let accounts = auth::claude::list_accounts().unwrap();
            assert_eq!(accounts.len(), 1);
            let saved = &accounts[0];
            assert_eq!(saved.access, "fixture-second");
            assert_ne!(saved.record_id, before.record_id, "a login is a new record");
            let got = (saved.email.as_deref(), saved.subscription_type.as_deref());
            if mixed || got != (email, plan) {
                wrong.push(format!(
                    "scriptable={scriptable}, profile {answer:?}: saved {got:?}, new token beside the old email: {mixed}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
