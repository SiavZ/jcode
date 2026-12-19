// Purpose: Exercise replacement, alias rotation, metadata enrichment and cross-process writer exclusion.
// Invariants: Reject conflicting workspaces without mutation and keep the sidecar lock effective across file replacement.
// Outbound module/file tree:
// crates/jcode-base/src/auth/codex_refresh_cas_tests.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/codex_refresh_cas.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: uuid [test]
use super::*;
use crate::auth::oauth::OAuthTokens;

struct HomeGuard(Option<std::ffi::OsString>);

impl HomeGuard {
    fn set(path: &std::path::Path) -> Self {
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", path);
        Self(previous)
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.0 {
            crate::env::set_var("JCODE_HOME", previous);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

fn account() -> OpenAiAccount {
    OpenAiAccount {
        record_id: None,
        label: "work".into(),
        access_token: "old-access".into(),
        refresh_token: "old-refresh".into(),
        id_token: Some("old-id-token".into()),
        account_id: Some("workspace-original".into()),
        expires_at: Some(1),
        email: Some("original@example.invalid".into()),
    }
}

fn response() -> OAuthTokens {
    OAuthTokens {
        access_token: "new-access".into(),
        refresh_token: "new-refresh".into(),
        id_token: None,
        expires_at: 42,
        scopes: Vec::new(),
    }
}

fn snapshot(account: &OpenAiAccount) -> RefreshAccount {
    let (workspace, email) = identity_claims(account);
    RefreshAccount {
        refresh_token: account.refresh_token.clone(),
        record_id: account.record_id.clone(),
        workspace,
        email,
    }
}

#[test]
fn shared_grant_refresh_keeps_distinct_openai_records_and_grants() {
    let mut original = account();
    original.record_id = Some(uuid::Uuid::new_v4().to_string());
    let mut alias = original.clone();
    alias.record_id = Some(uuid::Uuid::new_v4().to_string());
    alias.label = "alias".into();
    let mut separate = original.clone();
    separate.record_id = Some(uuid::Uuid::new_v4().to_string());
    separate.label = "separate-grant".into();
    separate.refresh_token = "separate-refresh".into();
    let mut other_workspace = original.clone();
    other_workspace.record_id = Some(uuid::Uuid::new_v4().to_string());
    other_workspace.label = "other-workspace".into();
    other_workspace.account_id = Some("other-workspace".into());
    let before = JcodeOpenAiAuthFile {
        openai_accounts: vec![original, alias, separate, other_workspace],
        active_openai_account: Some("work".into()),
    };
    for initiator in 0..2 {
        let mut auth = before.clone();
        let expected = snapshot(&auth.openai_accounts[initiator]);
        apply_refresh(&mut auth, &expected, &response()).unwrap();
        assert_eq!(auth.active_openai_account, before.active_openai_account);
        for (index, (saved, original)) in auth
            .openai_accounts
            .iter()
            .zip(&before.openai_accounts)
            .enumerate()
        {
            assert_eq!(saved.record_id, original.record_id);
            assert_eq!(saved.label, original.label);
            assert_eq!(saved.account_id, original.account_id);
            if index < 2 {
                assert_eq!(saved.access_token, "new-access");
                assert_eq!(saved.refresh_token, "new-refresh");
            } else {
                assert_eq!(
                    serde_json::to_value(saved).unwrap(),
                    serde_json::to_value(original).unwrap()
                );
            }
        }
    }
}

#[test]
fn refresh_cas_rejects_removed_rotated_reidentified_and_ambiguous_login() {
    let original = account();
    let expected = snapshot(&original);
    let mut rotated = original.clone();
    rotated.refresh_token = "replacement-refresh".into();
    let mut reidentified = original.clone();
    reidentified.account_id = Some("replacement-workspace".into());
    let mut duplicate = original.clone();
    duplicate.label = "duplicate".into();
    for accounts in [
        vec![],
        vec![rotated],
        vec![reidentified],
        vec![original.clone(), duplicate],
    ] {
        let mut auth = JcodeOpenAiAuthFile {
            openai_accounts: accounts,
            active_openai_account: Some("work".into()),
        };
        let before = serde_json::to_vec(&auth).unwrap();
        assert!(apply_refresh(&mut auth, &expected, &response()).is_err());
        assert_eq!(serde_json::to_vec(&auth).unwrap(), before);
    }
}

#[test]
fn refresh_cas_rename_preserves_metadata_id_token_and_default() {
    let mut original = account();
    let expected = snapshot(&original);
    original.label = "renamed".into();
    let mut auth = JcodeOpenAiAuthFile {
        openai_accounts: vec![original],
        active_openai_account: Some("renamed".into()),
    };
    apply_refresh(&mut auth, &expected, &response()).unwrap();
    let saved = &auth.openai_accounts[0];
    assert_eq!(saved.label, "renamed");
    assert_eq!(saved.id_token.as_deref(), Some("old-id-token"));
    assert_eq!(saved.account_id.as_deref(), Some("workspace-original"));
    assert_eq!(saved.email.as_deref(), Some("original@example.invalid"));
    assert_eq!(saved.refresh_token, "new-refresh");
    assert_eq!(auth.active_openai_account.as_deref(), Some("renamed"));
}

#[test]
fn refresh_cas_without_claims_uses_original_refresh_fingerprint() {
    let mut original = account();
    original.account_id = None;
    original.email = None;
    original.id_token = None;
    let expected = snapshot(&original);
    original.label = "renamed".into();
    let mut auth = JcodeOpenAiAuthFile {
        openai_accounts: vec![original],
        active_openai_account: None,
    };
    apply_refresh(&mut auth, &expected, &response()).unwrap();
    assert_eq!(auth.openai_accounts[0].label, "renamed");
    assert_eq!(auth.openai_accounts[0].refresh_token, "new-refresh");
}

#[test]
fn refresh_cas_rejects_response_for_different_workspace_without_mutation() {
    let original = account();
    let expected = snapshot(&original);
    let mut auth = JcodeOpenAiAuthFile {
        openai_accounts: vec![original],
        active_openai_account: Some("work".into()),
    };
    let before = serde_json::to_vec(&auth).unwrap();
    let mut tokens = response();
    let claims = serde_json::json!({
        "https://api.openai.com/auth": { "chatgpt_account_id": "different-workspace" }
    });
    tokens.id_token = Some(format!(
        "header.{}.signature",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap())
    ));
    assert!(apply_refresh(&mut auth, &expected, &tokens).is_err());
    assert_eq!(serde_json::to_vec(&auth).unwrap(), before);
}

// Runs only as a child of the next test, with a synthetic JCODE_HOME.
#[test]
fn refresh_cas_cross_process_writer_child() {
    if jcode_env::var_os("JCODE_TEST_REFRESH_CAS_CHILD").is_none() {
        return;
    }
    let path = jcode_auth_path()
        .unwrap()
        .with_file_name(".openai-auth.json.lock");
    let probe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    assert!(matches!(
        probe.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    println!("CAS_LOCK_HELD");
    use std::io::Write;
    std::io::stdout().flush().unwrap();
    // This must read/compare/write under the same sidecar lock as refresh.
    replace_account_if_unchanged(
        "work",
        Some("id:workspace-original"),
        OpenAiAccount {
            account_id: Some("workspace-replacement".into()),
            refresh_token: "replacement-refresh".into(),
            ..account()
        },
    )
    .unwrap();
}

#[test]
fn refresh_cas_sidecar_lock_coordinates_cross_process_replacement() {
    let _env = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = HomeGuard::set(temp.path());
    save_auth_file(&JcodeOpenAiAuthFile {
        openai_accounts: vec![account()],
        active_openai_account: Some("work".into()),
    })
    .unwrap();
    let lock = lock_auth_file().unwrap();
    let mut child = jcode_env::command(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "auth::codex::refresh_cas::tests::refresh_cas_cross_process_writer_child",
            "--nocapture",
        ])
        .env("JCODE_TEST_REFRESH_CAS_CHILD", "1")
        .env("JCODE_HOME", temp.path())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::BufRead;
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    loop {
        let mut line = String::new();
        assert_ne!(
            stdout.read_line(&mut line).unwrap(),
            0,
            "child must observe held lock"
        );
        if line.contains("CAS_LOCK_HELD") {
            break;
        }
    }
    // The child has verified exclusion while a refresh transaction owns the lock.
    let mut auth = load_auth_file_unlocked().unwrap();
    let expected = snapshot(&auth.openai_accounts[0]);
    apply_refresh(&mut auth, &expected, &response()).unwrap();
    save_auth_file_unlocked(&auth).unwrap();
    drop(lock);
    assert!(child.wait().unwrap().success());
    let auth = load_auth_file().unwrap();
    assert_eq!(auth.openai_accounts[0].refresh_token, "replacement-refresh");
    assert_eq!(
        auth.openai_accounts[0].account_id.as_deref(),
        Some("workspace-replacement")
    );
}

#[test]
fn refresh_cas_accepts_profile_enrichment_but_rejects_conflicting_known_claims() {
    let mut original = account();
    original.account_id = None;
    original.email = None;
    original.id_token = None;
    let expected = snapshot(&original);
    original.account_id = Some("newly-discovered-workspace".into());
    original.email = Some("hydrated@example.invalid".into());
    let mut auth = JcodeOpenAiAuthFile {
        openai_accounts: vec![original],
        active_openai_account: None,
    };
    apply_refresh(&mut auth, &expected, &response()).unwrap();
    assert_eq!(
        auth.openai_accounts[0].email.as_deref(),
        Some("hydrated@example.invalid")
    );
    assert_eq!(
        auth.openai_accounts[0].account_id.as_deref(),
        Some("newly-discovered-workspace")
    );

    let mut original = account();
    original.account_id = None;
    original.id_token = None;
    let expected = snapshot(&original);
    original.account_id = Some("newly-discovered-workspace".into());
    auth.openai_accounts = vec![original];
    apply_refresh(&mut auth, &expected, &response()).unwrap();

    let expected = snapshot(&account());
    auth.openai_accounts = vec![account()];
    auth.openai_accounts[0].email = Some("updated-address@example.invalid".into());
    apply_refresh(&mut auth, &expected, &response()).unwrap();

    let mut original = account();
    original.account_id = None;
    original.id_token = None;
    let expected = snapshot(&original);
    original.email = Some("conflicting@example.invalid".into());
    auth.openai_accounts = vec![original];
    let before = serde_json::to_vec(&auth).unwrap();
    assert!(apply_refresh(&mut auth, &expected, &response()).is_err());
    assert_eq!(serde_json::to_vec(&auth).unwrap(), before);
}
