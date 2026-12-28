// Purpose: Exercise reuse, renewal, rename and recreation of the account backing a running child.
// Invariants: A replacement record with the same label must not inherit the original pin.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/account_refresh.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Purpose: Verify live Claude credential recovery through the native host callback.

use super::*;
use jcode_base::auth::{claude, oauth};
use std::io::{BufRead, Read, Write};

struct AuthHome(Option<std::ffi::OsString>);

impl Drop for AuthHome {
    fn drop(&mut self) {
        oauth::set_token_url_override_for_tests(oauth::TokenUrlProvider::Claude, None);
        match self.0.take() {
            Some(previous) => jcode_base::env::set_var("JCODE_HOME", previous),
            None => jcode_base::env::remove_var("JCODE_HOME"),
        }
    }
}

#[tokio::test]
async fn live_oauth_refresh_reuses_rotated_tokens_and_renews_refused_tokens() {
    let _lock = jcode_base::storage::lock_test_env();
    let fake = Fake::new();
    let _home = AuthHome(jcode_env::var_os("JCODE_HOME"));
    jcode_base::env::set_var("JCODE_HOME", fake.root.join("home"));
    let account = claude::AnthropicAccount {
        record_id: None,
        label: "claude-test".into(),
        access: "fixture-original".into(),
        refresh: "fixture-refresh".into(),
        expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
        email: Some("fixture@example.invalid".into()),
        subscription_type: None,
        scopes: vec!["user:inference".into()],
    };
    let label = claude::upsert_account(account.clone()).unwrap();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: label.clone(),
        instances: vec![ClaudeCodeInstance {
            id: label.clone(),
            jcode_account: Some(label.clone()),
            ..Default::default()
        }],
        ..fake.settings()
    });
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    oauth::set_token_url_override_for_tests(
        oauth::TokenUrlProvider::Claude,
        Some(format!("http://{}/token", server.local_addr().unwrap())),
    );
    let mock = std::thread::spawn(move || {
        for (status, body) in [
            (
                "200 OK",
                json!({"access_token":"fixture-renewed", "refresh_token":"fixture-refresh-new",
                "expires_in":3600, "scope":"user:inference"}),
            ),
            (
                "400 Bad Request",
                json!({"error":"invalid_grant", "detail":"fixture-secret-response"}),
            ),
        ] {
            let (mut socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&socket);
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse::<usize>().unwrap();
                }
            }
            let mut payload = vec![0; length];
            reader.read_exact(&mut payload).unwrap();
            let payload: Value = serde_json::from_slice(&payload).unwrap();
            assert!(
                payload["refresh_token"]
                    .as_str()
                    .unwrap()
                    .starts_with("fixture-refresh")
            );
            let body = body.to_string();
            write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let mut messages = Vec::new();
    for (prompt, replacement, expected) in [
        ("oauthrefresh not_refused", None, "recovered"),
        ("oauthrefresh refused", Some("fixture-rotated"), "recovered"),
        ("oauthrefresh refused", None, "recovered"),
        ("oauthrefresh idle", None, "idle"),
        ("text", None, "Hello from fake claude"),
        ("oauthrefresh sessions", None, ""),
        ("oauthrefresh refused", None, ""),
    ] {
        messages.push(Message::user(prompt));
        let answer = |_: &str, _: &Value| {
            if let Some(token) = replacement {
                let mut rotated = account.clone();
                rotated.label = label.clone();
                rotated.access = token.into();
                claude::upsert_account(rotated).unwrap();
            }
            NativeToolResult::success("".into(), "ready".into())
        };
        let events = run_turn(&provider, &messages, Some(&answer)).await;
        assert!(
            matches!(events.last(), Some(StreamEvent::MessageEnd { .. })),
            "{events:?}"
        );
        assert_eq!(text(&events), expected);
        assert_eq!(
            errors(&events).is_empty(),
            !expected.is_empty(),
            "{events:?}"
        );
        assert_eq!(
            fake.launches().len(),
            1,
            "refresh must preserve the live child"
        );
        assert_eq!(fake.launches()[0]["oauth_refresh"], "1");
        assert_eq!(fake.launches()[0]["entrypoint"], "local-agent");
        messages.push(Message::assistant_text(expected));
        if prompt == "oauthrefresh idle" {
            tokio::time::timeout(Duration::from_secs(5), async {
                while !fake.root.join("idle-refreshed").exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
        }
    }
    mock.join().unwrap();
    let tokens: Vec<_> = fake
        .inputs()
        .iter()
        .filter_map(|row| {
            row["message"]["response"]["response"]["accessToken"]
                .as_str()
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(
        tokens,
        [
            "fixture-original",
            "fixture-rotated",
            "fixture-renewed",
            "fixture-renewed"
        ]
    );
    assert!(
        !serde_json::to_string(&fake.inputs())
            .unwrap()
            .contains("fixture-secret-response")
    );
    provider.shutdown().await;
    let own_login = fake.provider();
    run_turn(&own_login, &[Message::user("authfail")], None).await;
    assert!(fake.launches().last().unwrap()["oauth_refresh"].is_null());
    assert_eq!(fake.launches().last().unwrap()["entrypoint"], "sdk-ts");
    own_login.shutdown().await;
}

#[tokio::test]
async fn live_oauth_refresh_follows_the_original_record_after_rename_and_rejects_recreation() {
    let _lock = jcode_base::storage::lock_test_env();
    let fake = Fake::new();
    let _home = AuthHome(jcode_env::var_os("JCODE_HOME"));
    jcode_base::env::set_var("JCODE_HOME", fake.root.join("home"));
    let account = claude::AnthropicAccount {
        record_id: None,
        label: "claude-test".into(),
        access: "fixture-original".into(),
        refresh: "fixture-refresh".into(),
        expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
        email: Some("fixture@example.invalid".into()),
        subscription_type: None,
        scopes: vec!["user:inference".into()],
    };
    let label = claude::upsert_account(account.clone()).unwrap();
    let original = claude::pin_for_label(&label).unwrap();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: label.clone(),
        instances: vec![ClaudeCodeInstance {
            id: label.clone(),
            jcode_account: Some(label.clone()),
            ..Default::default()
        }],
        ..fake.settings()
    });
    let renamed = |_: &str, _: &Value| {
        claude::rename_account(&label, "renamed-login").unwrap();
        NativeToolResult::success("".into(), "ready".into())
    };
    let first = Message::user("oauthrefresh not_refused");
    let events = run_turn(&provider, std::slice::from_ref(&first), Some(&renamed)).await;
    assert_eq!(text(&events), "recovered", "{events:?}");
    assert_eq!(
        claude::resolve_pin(&original).as_deref(),
        Some("renamed-login")
    );
    // Restore the configured label so the next turn keeps the same child.
    claude::rename_account("renamed-login", &label).unwrap();
    let recreated = |_: &str, _: &Value| {
        claude::remove_account(&label).unwrap();
        let mut replacement = account.clone();
        replacement.label = label.clone();
        replacement.access = "fixture-replacement".into();
        let new_label = claude::upsert_account(replacement).unwrap();
        assert_eq!(new_label, label);
        assert_ne!(
            claude::pin_for_label(&label).unwrap().record_id,
            original.record_id
        );
        NativeToolResult::success("".into(), "ready".into())
    };
    let messages = [
        first,
        Message::assistant_text("recovered"),
        Message::user("oauthrefresh not_refused"),
    ];
    let events = run_turn(&provider, &messages, Some(&recreated)).await;
    assert!(!errors(&events).is_empty(), "{events:?}");
    assert_eq!(fake.launches().len(), 1);
    let inputs = serde_json::to_string(&fake.inputs()).unwrap();
    assert!(
        !inputs.contains("fixture-replacement"),
        "replacement reached the old child"
    );
    provider.shutdown().await;
}

/// Saves a login under the label of the only account, as each way to log in
/// does. A new refresh token makes a new record, a refreshed one keeps it.
fn log_in(email: Option<&str>, access: &str, refresh: &str) -> String {
    let label = claude::list_accounts().unwrap().pop();
    claude::upsert_account(claude::AnthropicAccount {
        record_id: None,
        label: label.map_or("claude-test".into(), |account| account.label),
        access: access.into(),
        refresh: refresh.into(),
        expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
        email: email.map(String::from),
        subscription_type: None,
        scopes: vec!["user:inference".into()],
    })
    .unwrap()
}

fn on_saved_login(fake: &Fake, label: &str) -> ClaudeCodeProvider {
    ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: label.into(),
        instances: vec![ClaudeCodeInstance {
            id: label.into(),
            jcode_account: Some(label.into()),
            ..Default::default()
        }],
        ..fake.settings()
    })
}

const FIRST: Option<&str> = Some("first@example.invalid");
const SECOND: Option<&str> = Some("second@example.invalid");

/// Another person's login can take the label of a saved account. It starts its
/// own session, with or without a model change and after a daemon restart. The
/// same person's keeps the session. With no email, only a refreshed token is
/// known to be the same login.
#[tokio::test]
async fn only_the_same_login_under_a_label_resumes_its_session() {
    let _lock = jcode_base::storage::lock_test_env();
    let _home = AuthHome(jcode_env::var_os("JCODE_HOME"));
    let mut wrong = Vec::new();
    for (login, before, after, refresh, same) in [
        ("another person", FIRST, SECOND, "fixture-new", false),
        ("same person", FIRST, FIRST, "fixture-new", true),
        ("refreshed, no email", None, None, "fixture-refresh", true),
        ("email found later", None, FIRST, "fixture-refresh", true),
        ("new login, no email", None, None, "fixture-new", false),
        ("unverified login", FIRST, None, "fixture-new", false),
    ] {
        for next in ["prompt", "model change", "daemon restart"] {
            let fake = Fake::new();
            jcode_base::env::set_var("JCODE_HOME", fake.root.join("home"));
            let label = log_in(before, "fixture-first", "fixture-refresh");
            let mut provider = on_saved_login(&fake, &label);
            let mut history = vec![Message::user("text")];
            let events = run_turn(&provider, &history, None).await;
            let stored = failed_restart::stored_id(&events);
            assert_eq!(log_in(after, "fixture-second", refresh), label);
            match next {
                "model change" => provider.set_model("claude-code:claude-sonnet-5").unwrap(),
                "daemon restart" => {
                    provider.shutdown().await;
                    provider = on_saved_login(&fake, &label);
                }
                _ => {}
            }
            history.extend([
                Message::assistant_text(&text(&events)),
                Message::user("session"),
            ]);
            let events = rewind::collect_with_hint(&provider, &history, Some(&stored)).await;
            provider.shutdown().await;
            let launches = fake.launches();
            assert_eq!(launches.len(), 2, "{login}, {next}: {events:?}");
            if failed_restart::resumes(&launches[1]) != same {
                wrong.push(format!("{login}, {next}: {}", text(&events)));
            }
            let seen = fake.inputs().last().unwrap()["message"].to_string();
            if seen.contains("previous_conversation") == same {
                wrong.push(format!("{login}, {next}: was sent {seen}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The child holds a follow-up when the login changes. The same person's new
/// login still gets it from that child. Another person's must not: a new
/// session is told to go on.
#[tokio::test]
async fn a_held_follow_up_stays_with_the_login_that_ran_it() {
    let _lock = jcode_base::storage::lock_test_env();
    let _home = AuthHome(jcode_env::var_os("JCODE_HOME"));
    for (after, same) in [(FIRST, true), (SECOND, false)] {
        let fake = Fake::new();
        jcode_base::env::set_var("JCODE_HOME", fake.root.join("home"));
        let label = log_in(FIRST, "fixture-first", "fixture-refresh");
        let provider = on_saved_login(&fake, &label);
        let mut history = vec![Message::user("selfdone")];
        let session = format!("session-fake-held-login-{same}");
        let (wake, _) = wake_and_turn(&provider, &session, &history).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        log_in(after, "fixture-second", "fixture-new");
        history.extend([Message::assistant_text("started"), Message::user(&wake)]);
        let events = run_turn(&provider, &history, None).await;
        provider.shutdown().await;
        let launches = fake.launches();
        assert_eq!(launches.len(), if same { 1 } else { 2 }, "{events:?}");
        assert_eq!(text(&events) == "continued", same, "{events:?}");
        assert!(
            launches[1..]
                .iter()
                .all(|launch| !failed_restart::resumes(launch))
        );
    }
}

/// A child kept for its own follow-up after the account's token changed runs
/// on the older credentials. Its limit is not reported as the current login's.
#[tokio::test]
async fn held_follow_up_on_an_older_token_reuses_no_limit_reset() {
    let _lock = jcode_base::storage::lock_test_env();
    let fake = Fake::new();
    let _home = AuthHome(jcode_env::var_os("JCODE_HOME"));
    jcode_base::env::set_var("JCODE_HOME", fake.root.join("home"));
    let account = claude::AnthropicAccount {
        record_id: None,
        label: "claude-test".into(),
        access: "fixture-original".into(),
        refresh: "fixture-refresh".into(),
        expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
        email: Some("fixture@example.invalid".into()),
        subscription_type: None,
        scopes: vec!["user:inference".into()],
    };
    let label = claude::upsert_account(account.clone()).unwrap();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: label.clone(),
        instances: vec![ClaudeCodeInstance {
            id: label.clone(),
            jcode_account: Some(label.clone()),
            ..Default::default()
        }],
        ..fake.settings()
    });
    let mut history = vec![Message::user("limit"), Message::user("selflimit 0")];
    let first = errors(&run_turn(&provider, &history[..1], None).await);
    assert!(
        first[0].1.is_some(),
        "the child reported a reset: {first:?}"
    );
    let wake = wake_and_turn(&provider, "session-fake-stale-token", &history)
        .await
        .0;
    tokio::time::sleep(Duration::from_millis(300)).await;
    claude::upsert_account(claude::AnthropicAccount {
        label,
        access: "fixture-rotated".into(),
        ..account
    })
    .unwrap();
    history.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let errs = errors(&run_turn(&provider, &history, None).await);
    assert_eq!(fake.launches().len(), 1, "the follow-up stays on its child");
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].0.contains("usage limit reached"), "{errs:?}");
    assert_eq!(errs[0].1, None, "{errs:?}");
    provider.shutdown().await;
}
