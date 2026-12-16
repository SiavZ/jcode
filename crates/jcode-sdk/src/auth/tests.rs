// Purpose: Check provider aliases, legacy response parsing and private diagnostics.
// Invariants: Installed CLI compatibility runs only with explicit opt-in and temporary homes.
// Outbound module/file tree:
// crates/jcode-sdk/src/auth/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sdk/src/auth.rs
// ├── crates/jcode-sdk/src/auth/login.rs
// ├── crates/jcode-sdk/src/auth/response.rs
// ├── crates/jcode-sdk/src/auth/tests/processes.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

/// Explicit opt-in: uses an installed CLI, isolated empty credential homes,
/// and only offline begin/cancel. Never opens a browser or exchanges tokens.
#[test]
#[ignore = "set JCODE_AUTH_TEST_BINARY to an installed CLI for compatibility validation"]
fn installed_cli_begin_cancel_isolated() {
    let binary =
        PathBuf::from(jcode_env::var_os("JCODE_AUTH_TEST_BINARY").expect("explicit CLI path"));
    for provider in ["claude", "openai"] {
        let home = tempfile::tempdir().unwrap();
        let client = AuthClient::new(AuthOptions {
            binary: binary.clone(),
            jcode_home: Some(home.path().to_owned()),
            socket: Some(home.path().join("absent-daemon.sock")),
            timeout: Duration::from_secs(20),
        });
        let flow = client.begin(provider, None).unwrap();
        let prompt = flow.start().unwrap();
        assert!(prompt.auth_url.starts_with("https://"));
        drop(prompt);
        flow.cancel().unwrap();
        assert!(!home.path().join("auth.json").exists());
        assert!(!home.path().join("openai-auth.json").exists());
        assert!(
            !home
                .path()
                .join("pending-login/flows")
                .join(&flow.0.flow_id)
                .join(format!("{provider}.json"))
                .exists()
        );
    }
}

#[test]
fn catalog_is_capability_filtered_and_uses_shared_aliases() {
    let client = AuthClient::default();
    assert_eq!(client.resolve_provider("OpenAI").unwrap().id, "openai");
    assert_eq!(client.resolve_provider("anthropic").unwrap().id, "claude");
    assert_eq!(
        client.resolve_provider("anthropic-api").unwrap().method,
        LoginMethod::ApiKey
    );
    assert_eq!(
        client.resolve_provider("gemini-api").unwrap().method,
        LoginMethod::ApiKey
    );
    assert_eq!(
        client.resolve_provider("jcode").unwrap().method,
        LoginMethod::ApiKey
    );
    assert!(client.resolve_provider("grok-build").is_none());
    for provider in client.providers() {
        assert_eq!(client.resolve_provider(provider.id), Some(provider));
        assert!(!provider.display_name.is_empty());
    }
    assert!(client.begin("jcode", None).is_err());
}

#[test]
fn legacy_validation_report_is_only_accepted_after_authenticated_completion() {
    let success = br#"{"status":"authenticated","provider":"openai"}"#;
    let mut legacy = success.to_vec();
    legacy.extend_from_slice(b"\n=== auth-test: OpenAI ===\nresult: PASS\n");
    for operation in [Operation::Callback, Operation::Code, Operation::Complete] {
        assert_eq!(
            parse_login_response(&legacy, operation).unwrap()["status"],
            "authenticated"
        );
    }
    for operation in [Operation::Begin, Operation::Cancel] {
        assert!(parse_login_response(&legacy, operation).is_err());
    }
    for invalid in [
        b"banner\n{\"status\":\"authenticated\"}".as_slice(),
        b"{\"status\":\"pending\"}\n=== auth-test: OpenAI ===\n",
        b"{\"status\":\"authenticated\"}\n{\"status\":\"failed\"}",
        b"{\"status\":\"authenticated\"}\nunrecognized private output",
    ] {
        let error = parse_login_response(invalid, Operation::Callback).unwrap_err();
        assert_eq!(
            error.message,
            "Invalid login response. Update Jcode and retry."
        );
    }
}

#[cfg(unix)]
mod processes;

#[test]
fn process_failure_diagnostics_never_echo_private_output() {
    for (stderr, expected) in [
        (
            "OAuth state mismatch: private-fixture-secret",
            "state mismatch",
        ),
        (
            "Pending openai login state expired private-fixture-secret",
            "expired",
        ),
        (
            "No pending openai login state found private-fixture-secret",
            "could not be found",
        ),
        (
            "unexpected argument '--flow-id' private-fixture-secret",
            "does not support",
        ),
        ("Permission denied private-fixture-secret", "permissions"),
        ("error sending request private-fixture-secret", "connection"),
        ("private-fixture-secret", "process failed"),
    ] {
        let error = login_process_failure(stderr.as_bytes());
        assert!(error.message.contains(expected), "{}", error.message);
        assert!(!error.message.contains("private-fixture-secret"));
    }
}
