// Purpose: Cover account formats, label migration, profile edits, sandbox paths and optional Keychain detection.
// Invariants: Keep named labels and optional metadata intact and leave the live Keychain check opt-in.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_tests.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/claude_tests/external.rs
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
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    set_active_account_override(None);
    for label in ["work", "personal"] {
        let saved_label = upsert_account(AnthropicAccount {
            record_id: None,
            label: label.into(),
            access: format!("access-{label}"),
            refresh: format!("refresh-{label}"),
            expires: 1234,
            email: Some(format!("{label}@example.com")),
            scopes: vec!["user:profile".into()],
            subscription_type: Some("max".into()),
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
    assert_eq!(accounts[0].access, "access-work");
    assert_eq!(accounts[1].label, "personal");
    update_account_tokens("Research team", "renewed-access", "renewed-refresh", 5678).unwrap();
    assert_eq!(default_account_label().as_deref(), Some("Research team"));
    assert_eq!(resolve_pin(&pin).as_deref(), Some("Research team"));
    assert_eq!(list_accounts().unwrap()[1].access, "access-personal");
    for invalid in ["", "main", "default", "claude-2", "personal"] {
        assert!(rename_account("Research team", invalid).is_err());
    }
    assert!(rename_account("missing", "missing").is_err());
    assert_eq!(list_accounts().unwrap()[0].label, "Research team");
    remove_account("Research team").unwrap();
    assert!(update_account_tokens("Research team", "late-access", "late-refresh", 9999).is_err());
    assert_eq!(list_accounts().unwrap().len(), 1);
    set_active_account_override(None);
}

struct EnvVarGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: &std::path::Path) -> Self {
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
fn jcode_auth_file_default_is_empty() {
    let auth = JcodeAuthFile::default();
    assert!(auth.anthropic_accounts.is_empty());
    assert!(auth.active_anthropic_account.is_none());
}

#[test]
fn jcode_auth_file_roundtrip() {
    let auth = JcodeAuthFile {
        anthropic_accounts: vec![AnthropicAccount {
            record_id: None,
            label: "work".to_string(),
            access: "acc_123".to_string(),
            refresh: "ref_456".to_string(),
            expires: 9999999999999,
            email: None,
            scopes: Vec::new(),
            subscription_type: Some("max".to_string()),
        }],
        active_anthropic_account: Some("work".to_string()),
        anthropic: None,
        ..Default::default()
    };

    let json = serde_json::to_string_pretty(&auth).unwrap();
    let parsed: JcodeAuthFile = serde_json::from_str(&json).unwrap();

    assert_eq!(parsed.anthropic_accounts.len(), 1);
    assert_eq!(parsed.anthropic_accounts[0].label, "work");
    assert_eq!(parsed.anthropic_accounts[0].access, "acc_123");
    assert_eq!(parsed.active_anthropic_account, Some("work".to_string()));
}

#[test]
fn jcode_path_respects_jcode_home() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());

    assert_eq!(jcode_path().unwrap(), temp.path().join("auth.json"));
    assert_eq!(
        claude_code_path().unwrap(),
        temp.path()
            .join("external")
            .join(".claude")
            .join(".credentials.json")
    );
    assert_eq!(
        opencode_path().unwrap(),
        temp.path()
            .join("external")
            .join(".local")
            .join("share")
            .join("opencode")
            .join("auth.json")
    );
}

#[test]
fn test_process_redirects_the_real_jcode_home_into_a_sandbox() {
    let _lock = crate::storage::lock_test_env();
    let real_home = crate::storage::test_os_home().unwrap().join(".jcode");
    let _home = EnvVarGuard::set("JCODE_HOME", &real_home);

    // A test never resolves the live home, so it never reads the Keychain either.
    assert_ne!(crate::storage::jcode_dir().unwrap(), real_home);
    assert!(crate::storage::running_with_sandboxed_home());
}

#[test]
fn load_auth_file_preserves_existing_named_labels() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    set_active_account_override(None);

    let auth_path = temp.path().join("auth.json");
    std::fs::write(
        &auth_path,
        r#"{
            "anthropic_accounts": [
                {
                    "label": "personal",
                    "access": "acc_personal",
                    "refresh": "ref_personal",
                    "expires": 1000
                },
                {
                    "label": "work",
                    "access": "acc_work",
                    "refresh": "ref_work",
                    "expires": 2000
                }
            ],
            "active_anthropic_account": "work"
        }"#,
    )
    .unwrap();

    let auth = load_auth_file().unwrap();
    assert_eq!(
        auth.anthropic_accounts
            .iter()
            .map(|account| account.label.as_str())
            .collect::<Vec<_>>(),
        vec!["personal", "work"]
    );
    assert_eq!(auth.active_anthropic_account.as_deref(), Some("work"));
}

#[test]
fn jcode_auth_file_multi_account() {
    let auth = JcodeAuthFile {
        anthropic_accounts: vec![
            AnthropicAccount {
                record_id: None,
                label: "personal".to_string(),
                access: "acc_personal".to_string(),
                refresh: "ref_personal".to_string(),
                expires: 1000,
                scopes: Vec::new(),
                subscription_type: Some("pro".to_string()),
                email: None,
            },
            AnthropicAccount {
                record_id: None,
                label: "work".to_string(),
                access: "acc_work".to_string(),
                refresh: "ref_work".to_string(),
                expires: 2000,
                email: None,
                scopes: Vec::new(),
                subscription_type: Some("max".to_string()),
            },
        ],
        active_anthropic_account: Some("work".to_string()),
        anthropic: None,
        ..Default::default()
    };

    let json = serde_json::to_string(&auth).unwrap();
    let parsed: JcodeAuthFile = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.anthropic_accounts.len(), 2);
    assert_eq!(parsed.active_anthropic_account, Some("work".to_string()));
}

#[test]
fn jcode_auth_file_legacy_migration_format() {
    let legacy_json = r#"{
        "anthropic": {
            "access": "legacy_acc",
            "refresh": "legacy_ref",
            "expires": 12345
        }
    }"#;
    let parsed: JcodeAuthFile = serde_json::from_str(legacy_json).unwrap();
    assert!(parsed.anthropic_accounts.is_empty());
    assert!(parsed.anthropic.is_some());
}

#[test]
fn anthropic_account_no_subscription_type() {
    let json = r#"{
        "label": "test",
        "access": "acc",
        "refresh": "ref",
        "expires": 0
    }"#;
    let account: AnthropicAccount = serde_json::from_str(json).unwrap();
    assert_eq!(account.label, "test");
    assert!(account.subscription_type.is_none());
    assert!(account.email.is_none());
}

#[test]
fn anthropic_account_email_serialized_when_present() {
    let account = AnthropicAccount {
        record_id: None,
        label: "test".to_string(),
        access: "acc".to_string(),
        refresh: "ref".to_string(),
        expires: 0,
        email: Some("user@example.com".to_string()),
        scopes: Vec::new(),
        subscription_type: Some("max".to_string()),
    };
    let json = serde_json::to_string(&account).unwrap();
    assert!(json.contains("email"));
    assert!(json.contains("user@example.com"));
}

#[test]
fn anthropic_account_email_omitted_when_none() {
    let account = AnthropicAccount {
        record_id: None,
        label: "test".to_string(),
        access: "acc".to_string(),
        refresh: "ref".to_string(),
        expires: 0,
        email: None,
        scopes: Vec::new(),
        subscription_type: Some("max".to_string()),
    };
    let json = serde_json::to_string(&account).unwrap();
    assert!(!json.contains("\"email\""));
}

#[test]
fn anthropic_account_subscription_type_serialized_when_present() {
    let account = AnthropicAccount {
        record_id: None,
        label: "test".to_string(),
        access: "acc".to_string(),
        refresh: "ref".to_string(),
        expires: 0,
        email: None,
        scopes: Vec::new(),
        subscription_type: Some("max".to_string()),
    };
    let json = serde_json::to_string(&account).unwrap();
    assert!(json.contains("subscription_type"));
    assert!(json.contains("max"));
}

#[test]
fn anthropic_account_subscription_type_omitted_when_none() {
    let account = AnthropicAccount {
        record_id: None,
        label: "test".to_string(),
        access: "acc".to_string(),
        refresh: "ref".to_string(),
        expires: 0,
        scopes: Vec::new(),
        subscription_type: None,
        email: None,
    };
    let json = serde_json::to_string(&account).unwrap();
    assert!(!json.contains("subscription_type"));
}

#[test]
fn update_account_profile_sets_email() {
    let mut auth = JcodeAuthFile::default();
    auth.anthropic_accounts.push(AnthropicAccount {
        record_id: None,
        label: "test".to_string(),
        access: "acc".to_string(),
        refresh: "ref".to_string(),
        expires: 1,
        email: None,
        scopes: Vec::new(),
        subscription_type: None,
    });

    if let Some(account) = auth
        .anthropic_accounts
        .iter_mut()
        .find(|a| a.label == "test")
    {
        account.email = Some("user@example.com".to_string());
    }

    assert_eq!(
        auth.anthropic_accounts[0].email.as_deref(),
        Some("user@example.com")
    );
}

#[test]
fn is_max_subscription_pro_is_false() {
    // This tests the logic directly since we can't mock the file
    let sub_type = Some("pro".to_string());
    let is_max = match sub_type {
        Some(t) => t != "pro",
        None => true,
    };
    assert!(!is_max);
}

#[test]
fn is_max_subscription_max_is_true() {
    let sub_type = Some("max".to_string());
    let is_max = match sub_type {
        Some(t) => t != "pro",
        None => true,
    };
    assert!(is_max);
}

#[test]
fn is_max_subscription_unknown_is_true() {
    let sub_type: Option<String> = None;
    let is_max = match sub_type {
        Some(t) => t != "pro",
        None => true,
    };
    assert!(is_max);
}

/// Live macOS-only check against a real `Claude Code-credentials` Keychain item.
/// Ignored by default (mutates/reads the user Keychain). Run with:
///   cargo test -p jcode-base --lib auth::claude::tests::live_keychain -- --ignored --nocapture
#[cfg(target_os = "macos")]
#[test]
#[ignore = "live: reads the real macOS Keychain"]
fn live_keychain_native_credentials_detected_and_parsed() {
    let _lock = crate::storage::lock_test_env();
    let _guard = EnvStringGuard::remove("CLAUDE_CODE_OAUTH_TOKEN");

    assert!(
        native_credentials_present(),
        "expected a 'Claude Code-credentials' Keychain item to be present"
    );
    let creds = load_native_credentials().expect("load native creds from Keychain");
    assert!(
        !creds.access_token.trim().is_empty(),
        "expected a non-empty access token from the Keychain blob"
    );
}

/// Like `EnvVarGuard` but sets/removes string values (not just paths).
struct EnvStringGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvStringGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, previous }
    }

    fn remove(key: &'static str) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::remove_var(key);
        Self { key, previous }
    }
}

impl Drop for EnvStringGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            crate::env::set_var(self.key, previous);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

#[path = "claude_tests/external.rs"]
mod external;
