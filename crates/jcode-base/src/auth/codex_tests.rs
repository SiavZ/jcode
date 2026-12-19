// Purpose: Exercise active switching, legacy consent, migration and the label serving a credential.
// Invariants: Read only approved legacy files and leave their permissions unchanged.
// Outbound module/file tree:
// crates/jcode-base/src/auth/codex_tests.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/codex/credentials.rs
// ├── crates/jcode-base/src/auth/codex_tests/claims.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use std::ffi::OsString;

#[test]
fn rename_saved_account_preserves_identity_default_and_other_accounts() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    set_active_account_override(None);
    for label in ["work", "personal"] {
        let saved_label = upsert_account(OpenAiAccount {
            record_id: None,
            label: label.into(),
            access_token: format!("access-{label}"),
            refresh_token: format!("refresh-{label}"),
            id_token: None,
            account_id: Some(format!("workspace-{label}")),
            expires_at: Some(1234),
            email: Some(format!("{label}@example.com")),
        })
        .unwrap();
        rename_account(&saved_label, label).unwrap();
    }
    set_active_account("work").unwrap();
    let pin = pin_for_label("work").unwrap();
    rename_account("work", "  Research team  ").unwrap();
    assert_eq!(default_account_label().as_deref(), Some("Research team"));
    assert_eq!(
        get_active_account_override().as_deref(),
        Some("Research team")
    );
    assert_eq!(resolve_pin(&pin).as_deref(), Some("Research team"));
    let accounts = list_accounts().unwrap();
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].label, "Research team");
    assert_eq!(accounts[0].access_token, "access-work");
    assert_eq!(accounts[1].label, "personal");
    update_account_tokens(
        "Research team",
        "renewed-access",
        "renewed-refresh",
        None,
        None,
        Some(5678),
    )
    .unwrap();
    assert_eq!(default_account_label().as_deref(), Some("Research team"));
    assert_eq!(resolve_pin(&pin).as_deref(), Some("Research team"));
    let renewed = list_accounts().unwrap();
    assert_eq!(renewed[0].account_id.as_deref(), Some("workspace-work"));
    assert_eq!(renewed[0].email.as_deref(), Some("work@example.com"));
    assert_eq!(renewed[1].access_token, "access-personal");
    for invalid in ["", "main", "default", "openai-2", "personal"] {
        assert!(rename_account("Research team", invalid).is_err());
    }
    assert!(rename_account("missing", "missing").is_err());
    assert_eq!(list_accounts().unwrap()[0].label, "Research team");
    remove_account("Research team").unwrap();
    assert!(
        update_account_tokens(
            "Research team",
            "late-access",
            "late-refresh",
            None,
            None,
            Some(9999)
        )
        .is_err()
    );
    assert_eq!(list_accounts().unwrap().len(), 1);
    set_active_account_override(None);
}

struct EnvVarGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, previous }
    }

    fn set_path(key: &'static str, value: &std::path::Path) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            crate::env::set_var(self.key, previous);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

#[test]
fn load_credentials_falls_back_to_env_api_key() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _api_key = EnvVarGuard::set("OPENAI_API_KEY", "sk-env-test");
    set_active_account_override(None);

    let creds = load_credentials().unwrap();
    assert_eq!(creds.access_token, "sk-env-test");
    assert!(creds.refresh_token.is_empty());
    assert!(creds.id_token.is_none());
    assert!(creds.expires_at.is_none());
}

#[test]
fn multi_account_active_switch_works() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    set_active_account_override(None);

    upsert_account(OpenAiAccount {
        record_id: None,
        label: "personal".to_string(),
        access_token: "at_personal".to_string(),
        refresh_token: "rt_personal".to_string(),
        id_token: None,
        account_id: Some("acct_personal".to_string()),
        expires_at: Some(10),
        email: Some("personal@example.com".to_string()),
    })
    .unwrap();
    upsert_account(OpenAiAccount {
        record_id: None,
        label: "work".to_string(),
        access_token: "at_work".to_string(),
        refresh_token: "rt_work".to_string(),
        id_token: None,
        account_id: Some("acct_work".to_string()),
        expires_at: Some(20),
        email: Some("work@example.com".to_string()),
    })
    .unwrap();

    assert_eq!(active_account_label().as_deref(), Some("openai-otter"));
    set_active_account("openai-fox").unwrap();
    assert_eq!(active_account_label().as_deref(), Some("openai-fox"));

    let creds = load_credentials().unwrap();
    assert_eq!(creds.access_token, "at_work");
    assert_eq!(creds.account_id.as_deref(), Some("acct_work"));
}

#[test]
fn load_auth_file_migrates_legacy_codex_tokens() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    set_active_account_override(None);

    let legacy_path = temp
        .path()
        .join("external")
        .join(".codex")
        .join("auth.json");
    std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    std::fs::write(
        &legacy_path,
        r#"{
            "tokens": {
                "access_token": "at_legacy",
                "refresh_token": "rt_legacy",
                "account_id": "acct_legacy",
                "expires_at": 1234
            }
        }"#,
    )
    .unwrap();

    let auth = load_auth_file().unwrap();
    assert!(auth.openai_accounts.is_empty());
    assert!(auth.active_openai_account.is_none());
    assert!(
        legacy_path.exists(),
        "expected legacy Codex auth file to remain untouched"
    );
}

#[test]
fn load_credentials_ignores_legacy_oauth_without_consent() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    set_active_account_override(None);

    let legacy_path = temp
        .path()
        .join("external")
        .join(".codex")
        .join("auth.json");
    std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    std::fs::write(
        &legacy_path,
        r#"{
            "tokens": {
                "access_token": "at_legacy",
                "refresh_token": "rt_legacy",
                "account_id": "acct_legacy",
                "expires_at": 1234
            },
            "OPENAI_API_KEY": "sk-legacy"
        }"#,
    )
    .unwrap();

    let err = load_credentials().unwrap_err();
    assert!(
        err.to_string()
            .contains("No OpenAI tokens or API key found"),
        "unexpected error: {err:#}"
    );

    let legacy: LegacyAuthFile =
        serde_json::from_str(&std::fs::read_to_string(&legacy_path).unwrap()).unwrap();
    assert!(legacy.tokens.is_some());
    assert_eq!(legacy.api_key.as_deref(), Some("sk-legacy"));
}

#[test]
fn load_credentials_reads_legacy_oauth_when_allowed() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _allow = EnvVarGuard::set(ALLOW_LEGACY_AUTH_ENV, "1");
    set_active_account_override(None);

    let legacy_path = temp
        .path()
        .join("external")
        .join(".codex")
        .join("auth.json");
    std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    std::fs::write(
        &legacy_path,
        r#"{
            "tokens": {
                "access_token": "at_legacy",
                "refresh_token": "rt_legacy",
                "account_id": "acct_legacy",
                "expires_at": 9999999999999
            }
        }"#,
    )
    .unwrap();

    let creds = load_credentials().unwrap();
    assert_eq!(creds.access_token, "at_legacy");
    assert_eq!(creds.refresh_token, "rt_legacy");
    assert!(
        legacy_path.exists(),
        "legacy auth file should remain in place"
    );
}

#[cfg(unix)]
#[test]
fn load_credentials_reads_legacy_oauth_without_changing_external_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _allow = EnvVarGuard::set(ALLOW_LEGACY_AUTH_ENV, "1");
    set_active_account_override(None);

    let legacy_path = temp
        .path()
        .join("external")
        .join(".codex")
        .join("auth.json");
    std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    std::fs::write(
        &legacy_path,
        r#"{
            "tokens": {
                "access_token": "at_legacy",
                "refresh_token": "rt_legacy",
                "account_id": "acct_legacy",
                "expires_at": 4102444800000
            }
        }"#,
    )
    .unwrap();
    std::fs::set_permissions(
        legacy_path.parent().unwrap(),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::set_permissions(&legacy_path, std::fs::Permissions::from_mode(0o644)).unwrap();

    let creds = load_credentials().expect("load legacy oauth");
    assert_eq!(creds.access_token, "at_legacy");

    let dir_mode = std::fs::metadata(legacy_path.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let file_mode = std::fs::metadata(&legacy_path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o755);
    assert_eq!(file_mode, 0o644);
}

#[test]
fn load_auth_file_preserves_existing_named_labels() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    set_active_account_override(None);

    let auth_path = temp.path().join("openai-auth.json");
    std::fs::write(
        &auth_path,
        r#"{
            "openai_accounts": [
                {
                    "label": "personal",
                    "access_token": "at_personal",
                    "refresh_token": "rt_personal"
                },
                {
                    "label": "work",
                    "access_token": "at_work",
                    "refresh_token": "rt_work"
                }
            ],
            "active_openai_account": "work"
        }"#,
    )
    .unwrap();

    let auth = load_auth_file().unwrap();
    assert_eq!(
        auth.openai_accounts
            .iter()
            .map(|account| account.label.as_str())
            .collect::<Vec<_>>(),
        vec!["personal", "work"]
    );
    assert_eq!(auth.active_openai_account.as_deref(), Some("work"));
}

#[test]
fn serving_account_label_follows_credentials_not_active_login() {
    let account = |label: &str, access: &str, refresh: &str, id: &str| OpenAiAccount {
        record_id: None,
        label: label.into(),
        access_token: access.into(),
        refresh_token: refresh.into(),
        id_token: None,
        account_id: Some(id.into()),
        expires_at: None,
        email: None,
    };
    let accounts = vec![
        account("otter", "a-otter", "r-otter", "acct-team"),
        account("fox", "a-fox", "r-fox", "acct-personal"),
    ];
    let creds = |access: &str, refresh: &str, id: Option<&str>| CodexCredentials {
        access_token: access.into(),
        refresh_token: refresh.into(),
        id_token: None,
        account_id: id.map(str::to_string),
        expires_at: None,
    };

    assert_eq!(
        account_label_for_credentials(&accounts, &creds("a-otter", "x", None)).as_deref(),
        Some("otter")
    );
    assert_eq!(
        account_label_for_credentials(&accounts, &creds("stale", "r-fox", None)).as_deref(),
        Some("fox")
    );
    // Both tokens rotated since load: the stable account id still identifies it.
    assert_eq!(
        account_label_for_credentials(&accounts, &creds("old", "old", Some("acct-team")))
            .as_deref(),
        Some("otter")
    );
    assert_eq!(
        account_label_for_credentials(&accounts, &creds("", "", None)),
        None
    );

    // An account id shared by two logins is ambiguous, never a guess.
    let mut shared = accounts.clone();
    shared.push(account("otter-2", "a2", "r2", "acct-team"));
    assert_eq!(
        account_label_for_credentials(&shared, &creds("old", "old", Some("acct-team"))),
        None
    );
}

#[test]
fn subscription_type_comes_from_account_scoped_jwt_claims() {
    for plan in ["pro", "promax", "team", "future-plan"] {
        let payload =
            serde_json::json!({"https://api.openai.com/auth": {"chatgpt_plan_type": plan}});
        let token = format!(
            "header.{}.signature",
            URL_SAFE_NO_PAD.encode(payload.to_string())
        );
        assert_eq!(extract_subscription_type(&token).as_deref(), Some(plan));
    }
    for token in [
        "opaque-token",
        "header.e30.signature",
        "header.invalid.signature",
    ] {
        assert_eq!(extract_subscription_type(token), None);
    }
}

#[path = "codex_tests/claims.rs"]
mod claims;
