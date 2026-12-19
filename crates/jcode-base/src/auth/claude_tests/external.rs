// Purpose: Check Claude Code source precedence, wrapped and bare tokens, expiry formats, scopes and OpenCode files.
// Invariants: Reject empty input and preserve external permissions and path-specific consent.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_tests/external.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn claude_code_credentials_format() {
    let json = r#"{
        "claudeAiOauth": {
            "accessToken": "at_12345",
            "refreshToken": "rt_67890",
            "expiresAt": 9999999999999,
            "subscriptionType": "max"
        }
    }"#;
    let file: CredentialsFile = serde_json::from_str(json).unwrap();
    let oauth = file.claude_ai_oauth.unwrap();
    assert_eq!(oauth.access_token, "at_12345");
    assert_eq!(oauth.refresh_token, "rt_67890");
    assert_eq!(oauth.expires_at, 9999999999999);
    assert_eq!(oauth.subscription_type, Some("max".to_string()));
}

#[test]
fn claude_code_credentials_no_subscription() {
    let json = r#"{
        "claudeAiOauth": {
            "accessToken": "at",
            "refreshToken": "rt",
            "expiresAt": 0
        }
    }"#;
    let file: CredentialsFile = serde_json::from_str(json).unwrap();
    let oauth = file.claude_ai_oauth.unwrap();
    assert!(oauth.subscription_type.is_none());
}

#[test]
fn claude_code_credentials_missing_oauth() {
    let json = r#"{}"#;
    let file: CredentialsFile = serde_json::from_str(json).unwrap();
    assert!(file.claude_ai_oauth.is_none());
}

#[cfg(unix)]
#[test]
fn load_claude_code_credentials_does_not_change_external_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("tempdir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());

    let path = claude_code_path().expect("claude code path");
    std::fs::create_dir_all(path.parent().unwrap()).expect("create dir");
    std::fs::write(
        &path,
        r#"{"claudeAiOauth":{"accessToken":"at","refreshToken":"rt","expiresAt":4102444800000}}"#,
    )
    .expect("write file");
    std::fs::set_permissions(
        path.parent().unwrap(),
        std::fs::Permissions::from_mode(0o755),
    )
    .expect("set dir perms");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
        .expect("set file perms");

    let _ = load_claude_code_credentials().expect("load external claude creds");

    let dir_mode = std::fs::metadata(path.parent().unwrap())
        .expect("stat dir")
        .permissions()
        .mode()
        & 0o777;
    let file_mode = std::fs::metadata(&path)
        .expect("stat file")
        .permissions()
        .mode()
        & 0o777;

    assert_eq!(dir_mode, 0o755);
    assert_eq!(file_mode, 0o644);
}

#[test]
fn opencode_credentials_format() {
    let json = r#"{
        "anthropic": {
            "access": "oc_acc",
            "refresh": "oc_ref",
            "expires": 1234567890
        }
    }"#;
    let auth: OpenCodeAuth = serde_json::from_str(json).unwrap();
    let anthropic = auth.anthropic.unwrap();
    assert_eq!(anthropic.access, "oc_acc");
    assert_eq!(anthropic.refresh, "oc_ref");
    assert_eq!(anthropic.expires, 1234567890);
}

#[test]
fn opencode_credentials_no_anthropic() {
    let json = r#"{}"#;
    let auth: OpenCodeAuth = serde_json::from_str(json).unwrap();
    assert!(auth.anthropic.is_none());
}

#[test]
fn active_account_override_roundtrip() {
    set_active_account_override(Some("test-override".to_string()));
    assert_eq!(
        get_active_account_override(),
        Some("test-override".to_string())
    );
    set_active_account_override(None);
    assert_eq!(get_active_account_override(), None);
}

#[test]
fn parse_blob_accepts_wrapped_file_form() {
    let json = r#"{
        "claudeAiOauth": {
            "accessToken": "at_file",
            "refreshToken": "rt_file",
            "expiresAt": 9999999999999,
            "subscriptionType": "max",
            "scopes": ["user:inference", "user:profile"]
        }
    }"#;
    let creds = parse_claude_code_credentials_blob(json).expect("parse wrapped");
    assert_eq!(creds.access_token, "at_file");
    assert_eq!(creds.refresh_token, "rt_file");
    assert_eq!(creds.expires_at, 9999999999999);
    assert_eq!(creds.subscription_type, Some("max".to_string()));
    assert_eq!(creds.scopes, vec!["user:inference", "user:profile"]);
}

#[test]
fn parse_blob_accepts_bare_keychain_form_with_numeric_expiry() {
    // The macOS Keychain stores a bare OAuth object (no claudeAiOauth wrapper).
    let json = r#"{
        "accessToken": "sk-ant-oat01-abc",
        "refreshToken": "sk-ant-ort01-xyz",
        "expiresAt": 4102444800000
    }"#;
    let creds = parse_claude_code_credentials_blob(json).expect("parse bare numeric");
    assert_eq!(creds.access_token, "sk-ant-oat01-abc");
    assert_eq!(creds.refresh_token, "sk-ant-ort01-xyz");
    assert_eq!(creds.expires_at, 4102444800000);
}

#[test]
fn parse_blob_accepts_rfc3339_string_expiry() {
    // Some Keychain blobs store expiresAt as an RFC 3339 timestamp string.
    let json = r#"{
        "accessToken": "at",
        "refreshToken": "rt",
        "expiresAt": "2027-02-18T07:00:00.000Z"
    }"#;
    let creds = parse_claude_code_credentials_blob(json).expect("parse rfc3339");
    let expected = chrono::DateTime::parse_from_rfc3339("2027-02-18T07:00:00.000Z")
        .unwrap()
        .timestamp_millis();
    assert_eq!(creds.expires_at, expected);
    assert!(creds.expires_at > 0);
}

#[test]
fn parse_blob_accepts_space_delimited_scope_string() {
    let json = r#"{
        "accessToken": "at",
        "refreshToken": "rt",
        "expiresAt": 1,
        "scopes": "user:inference user:profile"
    }"#;
    let creds = parse_claude_code_credentials_blob(json).expect("parse scope string");
    assert_eq!(creds.scopes, vec!["user:inference", "user:profile"]);
}

#[test]
fn parse_blob_missing_expiry_defaults_to_zero() {
    let json = r#"{ "accessToken": "at", "refreshToken": "rt" }"#;
    let creds = parse_claude_code_credentials_blob(json).expect("parse no expiry");
    assert_eq!(creds.expires_at, 0);
}

#[test]
fn parse_blob_rejects_empty_token() {
    let json = r#"{ "accessToken": "", "refreshToken": "" }"#;
    assert!(parse_claude_code_credentials_blob(json).is_err());
}

#[test]
fn parse_blob_rejects_empty_input() {
    assert!(parse_claude_code_credentials_blob("").is_err());
    assert!(parse_claude_code_credentials_blob("   ").is_err());
}

#[test]
fn env_token_credentials_parse_json_blob() {
    let _lock = crate::storage::lock_test_env();
    let _guard = EnvStringGuard::set(
        "CLAUDE_CODE_OAUTH_TOKEN",
        r#"{"accessToken":"at_env","refreshToken":"rt_env","expiresAt":4102444800000}"#,
    );
    let creds = load_claude_code_env_credentials().expect("env creds");
    assert_eq!(creds.access_token, "at_env");
    assert_eq!(creds.refresh_token, "rt_env");
    assert_eq!(creds.expires_at, 4102444800000);
}

#[test]
fn env_token_credentials_parse_bare_token() {
    let _lock = crate::storage::lock_test_env();
    let _guard = EnvStringGuard::set("CLAUDE_CODE_OAUTH_TOKEN", "sk-ant-oat01-bareToken");
    let creds = load_claude_code_env_credentials().expect("bare env creds");
    assert_eq!(creds.access_token, "sk-ant-oat01-bareToken");
    assert!(creds.refresh_token.is_empty());
    assert_eq!(creds.expires_at, 0);
}

#[test]
fn env_token_absent_yields_none() {
    let _lock = crate::storage::lock_test_env();
    let _guard = EnvStringGuard::remove("CLAUDE_CODE_OAUTH_TOKEN");
    assert!(load_claude_code_env_credentials().is_none());
}

#[test]
fn claude_config_dir_selects_external_file_without_inheriting_other_path_consent() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let first = temp.path().join("first-claude-config");
    let second = temp.path().join("second-claude-config");
    let _config = EnvVarGuard::set("CLAUDE_CONFIG_DIR", &first);
    let first_path = first.join(".credentials.json");
    assert_eq!(claude_code_path().unwrap(), first_path);
    assert_eq!(jcode_path().unwrap(), temp.path().join("auth.json"));
    std::fs::create_dir_all(&first).unwrap();
    std::fs::write(&first_path, "synthetic fixture").unwrap();

    crate::config::Config::allow_external_auth_source_for_path(
        CLAUDE_CODE_AUTH_SOURCE_ID,
        &first_path,
    )
    .unwrap();
    assert!(
        crate::config::Config::external_auth_source_allowed_for_path(
            CLAUDE_CODE_AUTH_SOURCE_ID,
            &first_path,
        )
    );
    crate::env::set_var("CLAUDE_CONFIG_DIR", &second);
    let second_path = second.join(".credentials.json");
    assert_eq!(claude_code_path().unwrap(), second_path);
    assert!(
        !crate::config::Config::external_auth_source_allowed_for_path(
            CLAUDE_CODE_AUTH_SOURCE_ID,
            &second_path,
        )
    );
}

#[test]
fn trusted_config_dir_file_precedes_consented_native_env_token() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let config_dir = temp.path().join("claude-config");
    let _config = EnvVarGuard::set("CLAUDE_CONFIG_DIR", &config_dir);
    let _native = EnvVarGuard::set(
        "CLAUDE_CODE_OAUTH_TOKEN",
        std::path::Path::new("native-test-token"),
    );
    std::fs::create_dir_all(&config_dir).unwrap();
    let path = config_dir.join(".credentials.json");
    std::fs::write(
        &path,
        r#"{"claudeAiOauth":{"accessToken":"file-test-token","refreshToken":"file-refresh","expiresAt":4102444800000}}"#,
    ).unwrap();

    crate::config::Config::allow_external_auth_source_for_path(CLAUDE_CODE_AUTH_SOURCE_ID, &path)
        .unwrap();
    crate::config::Config::allow_external_auth_source(CLAUDE_CODE_NATIVE_AUTH_SOURCE_ID).unwrap();
    assert_eq!(load_credentials().unwrap().access_token, "file-test-token");
}

#[test]
fn sandboxed_jcode_home_is_detected_without_hiding_explicit_env_credentials() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());

    assert!(crate::storage::running_with_sandboxed_home());

    let _token = EnvVarGuard::set(
        CLAUDE_CODE_OAUTH_TOKEN_ENV,
        std::path::Path::new("test-token"),
    );
    assert!(native_credentials_present());
}
