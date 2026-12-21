// Purpose: Test state labels, rejection classification, fingerprinting and multi-account retry suppression.
// Invariants: Keep absent and rejected credentials distinct and preserve rejection of previous tokens after another account succeeds.
// Outbound module/file tree:
// crates/jcode-base/src/auth/refresh_state/tests.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn format_record_label_prefers_failure_details() {
    let record = ProviderRefreshRecord {
        last_attempt_ms: chrono::Utc::now().timestamp_millis(),
        last_success_ms: Some(chrono::Utc::now().timestamp_millis()),
        last_error: Some("refresh denied".to_string()),
        rejected_refresh_fingerprint: None,
        rejected_refresh_fingerprints: Vec::new(),
    };
    assert!(format_record_label(&record).contains("failed"));
    assert!(format_record_label(&record).contains("refresh denied"));
}

#[test]
fn format_record_label_reports_success() {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let record = ProviderRefreshRecord {
        last_attempt_ms: now_ms,
        last_success_ms: Some(now_ms),
        last_error: None,
        rejected_refresh_fingerprint: None,
        rejected_refresh_fingerprints: Vec::new(),
    };
    assert!(format_record_label(&record).starts_with("ok "));
}

#[test]
fn permanent_rejection_is_distinguished_from_transient_failure() {
    // Only unrecoverable responses may suppress future refresh attempts.
    // Misclassifying a transient error would strand a still-valid token.
    for permanent in [
        r#"{"error": "invalid_grant", "error_description": "Refresh token not found or invalid"}"#,
        "code: refresh_token_invalidated",
        "code: refresh_token_reused",
        "Your refresh token has already been used to generate a new access token.",
        "Invalid refresh token",
        "token has been revoked",
        "Claude OAuth refresh token was previously rejected by Anthropic and cannot be refreshed. Run `jcode login --provider claude` to mint a fresh token.",
        "openai refresh token was previously rejected by the provider and cannot be refreshed.",
    ] {
        assert!(
            error_is_permanent_rejection(permanent),
            "{permanent} should be permanent"
        );
    }

    for transient in [
        "error sending request for url (https://claude.com): connection reset",
        "503 Service Unavailable",
        "operation timed out",
        "Claude token refresh failed: 503 Service Unavailable",
    ] {
        assert!(
            !error_is_permanent_rejection(transient),
            "{transient} must stay retryable"
        );
    }
}

#[test]
fn refresh_token_fingerprint_never_leaks_the_token() {
    let token = "sk-ant-ort01-super-secret-value";
    let fingerprint = refresh_token_fingerprint(token);
    assert!(!fingerprint.contains("secret"));
    assert!(!token.contains(&fingerprint));
    // Stable across calls, and distinct per token, so a re-login mints a
    // different fingerprint and refresh resumes with nothing to clear.
    assert_eq!(fingerprint, refresh_token_fingerprint(token));
    assert_ne!(fingerprint, refresh_token_fingerprint("sk-ant-ort01-other"));
    // An empty token is never "known rejected"; there is nothing to skip.
    assert!(!refresh_token_is_known_rejected("claude", ""));
}

#[test]
fn permanent_rejection_suppresses_retries_until_a_new_token_is_minted() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()
        .expect("auth test sandbox should initialize");

    let dead = "sk-ant-ort01-dead";
    let fresh = "sk-ant-ort01-fresh";

    // Nothing recorded yet: refresh must still be attempted.
    assert!(!refresh_token_is_known_rejected("claude", dead));

    // A transient failure must NOT suppress retries; the token may recover.
    record_failure("claude", "connection reset").expect("record transient failure");
    assert!(!refresh_token_is_known_rejected("claude", dead));

    // A permanent rejection suppresses further attempts for that token only.
    record_permanent_rejection("claude", dead, "invalid_grant")
        .expect("record permanent rejection");
    assert!(refresh_token_is_known_rejected("claude", dead));
    assert!(
        !refresh_token_is_known_rejected("claude", fresh),
        "a different token must still be attempted"
    );
    assert!(
        !refresh_token_is_known_rejected("openai", dead),
        "suppression must not leak across providers"
    );

    // The token itself is never persisted, only its fingerprint.
    let raw = std::fs::read_to_string(status_path().expect("status path"))
        .expect("refresh state should be written");
    assert!(!raw.contains(dead), "refresh token must never be persisted");

    // A successful fresh login never makes an old rejected token usable.
    record_success("claude").expect("record success");
    assert!(refresh_token_is_known_rejected("claude", dead));
    assert!(!refresh_token_is_known_rejected("claude", fresh));
}

#[test]
fn cred_state_tracks_the_credential_lifecycle() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()
        .expect("auth test sandbox should initialize");

    let token = "openai-refresh-token";

    // Nothing recorded at all.
    assert_eq!(cred_state("openai", Some(token)), CredState::Absent);

    // A success makes it verified and usable.
    record_success("openai").expect("record success");
    assert_eq!(cred_state("openai", Some(token)), CredState::Verified);
    assert!(cred_state("openai", Some(token)).is_retryable());

    // A transient failure is stale: still worth retrying.
    record_failure("openai", "connection reset").expect("record failure");
    assert_eq!(cred_state("openai", Some(token)), CredState::Stale);
    assert!(cred_state("openai", Some(token)).is_retryable());

    // A permanent rejection is terminal for this token only.
    record_permanent_rejection("openai", token, "refresh_token_invalidated")
        .expect("record rejection");
    assert_eq!(cred_state("openai", Some(token)), CredState::Rejected);
    assert!(!cred_state("openai", Some(token)).is_retryable());
    assert!(!cred_state("openai", Some(token)).is_usable());
    assert_eq!(
        cred_state("openai", Some("freshly-minted")),
        CredState::Stale
    );
}

#[test]
fn rejected_tokens_survive_other_account_rejection_and_success() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let first = "first-account-rejected-refresh";
    let second = "second-account-rejected-refresh";
    // Existing files contain only the singular fingerprint field.
    let legacy = serde_json::json!({
        "claude": {
            "last_attempt_ms": 1,
            "rejected_refresh_fingerprint": refresh_token_fingerprint(first)
        }
    });
    crate::storage::write_json(&status_path().unwrap(), &legacy).unwrap();
    assert!(refresh_token_is_known_rejected("claude", first));
    record_permanent_rejection("claude", second, "invalid_grant").unwrap();
    record_success("claude").unwrap();
    record_failure("claude", "temporary network failure").unwrap();
    for token in [first, second] {
        assert!(refresh_token_is_known_rejected("claude", token));
        assert!(ensure_refresh_allowed("claude", token, "sign in again").is_err());
        assert!(!refresh_token_is_known_rejected("openai", token));
    }
    assert!(!refresh_token_is_known_rejected(
        "claude",
        "new-account-refresh"
    ));
    let raw = std::fs::read_to_string(status_path().unwrap()).unwrap();
    assert!(!raw.contains(first) && !raw.contains(second));
    assert_eq!(
        get("claude").unwrap().rejected_refresh_fingerprints.len(),
        2
    );
}

#[test]
fn absent_and_rejected_never_share_a_user_facing_label() {
    // The live bug this prevents: the onboarding banner said
    // "GitHub Copilot - login expired" while auth status reported
    // `copilot=not_configured`. One label function, one answer.
    assert_ne!(
        CredState::Absent.user_facing_label(),
        CredState::Rejected.user_facing_label()
    );
    assert!(
        CredState::Absent
            .user_facing_label()
            .contains("not configured")
    );
    assert!(CredState::Rejected.user_facing_label().contains("expired"));
}

#[test]
fn ensure_refresh_allowed_blocks_only_the_rejected_token() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()
        .expect("auth test sandbox should initialize");

    let dead = "dead-token";
    assert!(ensure_refresh_allowed("openai", dead, "hint").is_ok());

    record_permanent_rejection("openai", dead, "your session has ended").expect("record rejection");
    let err = ensure_refresh_allowed("openai", dead, "Run `jcode login`.")
        .expect_err("a rejected token must not be refreshed again");
    assert!(err.to_string().contains("Run `jcode login`."));
    assert!(ensure_refresh_allowed("openai", "new-token", "hint").is_ok());
}

#[test]
fn record_refresh_outcome_routes_permanent_and_transient_failures() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()
        .expect("auth test sandbox should initialize");

    let token = "gemini-token";

    let transient: Result<()> = Err(anyhow::anyhow!("503 Service Unavailable"));
    record_refresh_outcome("gemini", token, &transient);
    assert_eq!(cred_state("gemini", Some(token)), CredState::Stale);

    let permanent: Result<()> = Err(anyhow::anyhow!("invalid_grant"));
    record_refresh_outcome("gemini", token, &permanent);
    assert_eq!(cred_state("gemini", Some(token)), CredState::Rejected);

    // Success after a re-login clears the terminal state.
    let ok: Result<()> = Ok(());
    record_refresh_outcome("gemini", "new-token", &ok);
    assert_eq!(cred_state("gemini", Some("new-token")), CredState::Verified);
}

#[test]
fn every_provider_permanent_phrasing_is_classified() {
    // Each of these is the literal wording one provider returns for a dead
    // refresh token. Missing one reintroduces the infinite-retry bug for
    // that provider specifically, which is exactly how OpenAI regressed.
    for (provider, message) in [
        (
            "openai",
            "OpenAI token refresh failed: {\"error\":{\"message\":\"Your session has ended. Please log in again.\",\"code\":\"refresh_token_invalidated\"}}",
        ),
        (
            "claude",
            "{\"error\": \"invalid_grant\", \"error_description\": \"Refresh token not found or invalid\"}",
        ),
        (
            "cursor",
            "Cursor refresh token was rejected; Cursor requested logout/login. Re-run Cursor login, then retry auth-test.",
        ),
        (
            "google",
            "invalid_grant: Token has been expired or revoked.",
        ),
    ] {
        assert!(
            error_is_permanent_rejection(message),
            "{provider} permanent failure must be terminal, got retryable: {message}"
        );
    }
}
