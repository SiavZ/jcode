// Purpose: Exercise both providers across failed writes, process interruption and cleanup failure during rename.
// Invariants: Isolate worker homes and verify the chosen account retains its original pool consent at every commit boundary.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_pool_rename_tests.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_pins_fixture_tests.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_pool_rename.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// └── external: std [test]
//! Regress pool consent before, during, and after interrupted account renames.
use super::*;
use crate::auth::account_pins::tests::TestHome;
use crate::auth::account_pins::{claude_pin, openai_pin, resolve_claude, resolve_openai};
use crate::auth::{AccountPin, claude, codex};
fn saved(provider: &str, name: &str) -> String {
    if provider == "openai" {
        codex::upsert_account(codex::OpenAiAccount {
            record_id: None,
            label: name.into(),
            access_token: format!("{name}-access"),
            refresh_token: format!("{name}-refresh"),
            account_id: Some(name.into()),
            email: None,
            id_token: None,
            expires_at: Some(i64::MAX),
        })
        .unwrap()
    } else {
        claude::upsert_account(claude::AnthropicAccount {
            record_id: None,
            label: name.into(),
            access: format!("{name}-access"),
            refresh: format!("{name}-refresh"),
            expires: i64::MAX,
            email: Some(format!("{name}@example.test")),
            subscription_type: None,
            scopes: vec![],
        })
        .unwrap()
    }
}
fn rename(provider: &str, old: &str, new: &str) -> Result<()> {
    if provider == "openai" {
        codex::rename_account(old, new)
    } else {
        claude::rename_account(old, new)
    }
}
fn pin(provider: &str, label: &str) -> AccountPin {
    if provider == "openai" {
        openai_pin(label)
    } else {
        claude_pin(label)
    }
    .unwrap()
}
fn resolve(provider: &str, pin: &AccountPin) -> String {
    if provider == "openai" {
        resolve_openai(pin)
    } else {
        resolve_claude(pin)
    }
    .unwrap()
}
fn bytes(provider: &str) -> Vec<u8> {
    let name = if provider == "openai" {
        "openai-auth.json"
    } else {
        "auth.json"
    };
    std::fs::read(crate::storage::jcode_dir().unwrap().join(name)).unwrap()
}

fn rename_saved_account(provider: &str, old: &str, new: &str) -> Result<AccountPin> {
    rename(provider, old, new)?;
    Ok(pin(provider, new))
}
#[test]
fn rename_preserves_pool_policy_order_and_replaces_stale_destination_policy() {
    use crate::auth::account_pool::{AccountPool, account_key};
    let _home = TestHome::new();
    for provider in ["claude", "openai"] {
        for excluded in [false, true] {
            let original = saved(provider, "policy-source");
            let old = account_key(provider, Some(&original));
            let name = format!("Policy {provider} {excluded}");
            let new = account_key(provider, Some(&name));
            let mut pool = AccountPool {
                members: vec!["before".into(), old.clone(), "after".into(), new.clone()],
                excluded: if excluded {
                    vec![old.clone()]
                } else {
                    vec![new.clone()]
                },
                ..Default::default()
            };
            pool.set_priority(&old, 7);
            pool.set_priority(&new, 99);
            pool.save().unwrap();
            let expected = pin(provider, &original);
            let renamed = rename_saved_account(provider, &original, &name).unwrap();
            assert_eq!(renamed.record_id, expected.record_id);
            assert_eq!(resolve(provider, &expected), name);
            let pool = AccountPool::load();
            assert_eq!(pool.members, ["before", &new, "after"]);
            assert_eq!(
                pool.excluded,
                if excluded { vec![new.clone()] } else { vec![] }
            );
            assert_eq!(pool.priority(&new), 7);
            assert!(!pool.priorities.contains_key(&old));
            assert_eq!(pool.is_member(&new, true), !excluded);
        }
    }
}

#[test]
fn rename_rejects_unreadable_pool_without_changing_credentials_or_selection() {
    let _home = TestHome::new();
    let path = crate::storage::jcode_dir()
        .unwrap()
        .join("account-pool.json");
    for provider in ["claude", "openai"] {
        let original = saved(provider, "pool-error-source");
        crate::auth::account_store::set_runtime_active_override(provider, Some(original.clone()));
        let before = bytes(provider);
        for malformed in [false, true] {
            if malformed {
                std::fs::write(&path, b"invalid-json").unwrap();
            } else {
                std::fs::create_dir(&path).unwrap();
            }
            assert!(rename_saved_account(provider, &original, "Rejected Name").is_err());
            assert_eq!(bytes(provider), before);
            assert_eq!(
                crate::auth::account_store::runtime_active_override(provider),
                Some(original.clone())
            );
            if malformed {
                assert_eq!(std::fs::read(&path).unwrap(), b"invalid-json");
                std::fs::remove_file(&path).unwrap();
            } else {
                assert!(path.is_dir());
                std::fs::remove_dir(&path).unwrap();
            }
        }
    }
}

#[test]
fn rename_restores_exact_pool_bytes_when_credential_commit_fails() {
    let _home = TestHome::new();
    let path = crate::storage::jcode_dir()
        .unwrap()
        .join("account-pool.json");
    let before = b"{\n\"members\":[\"openai:original\"],\"excluded\":[],\"priorities\":{\"openai:original\":7}}\n";
    std::fs::write(&path, before).unwrap();
    let result =
        crate::auth::account_pool::save_renamed_account("openai", "original", "new", || {
            assert_eq!(
                crate::auth::account_pool::AccountPool::load().members,
                ["openai:original", "openai:new"]
            );
            anyhow::bail!("credential commit rejected")
        });
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("credential commit rejected")
    );
    assert_eq!(std::fs::read(path).unwrap(), before);
}

fn rename_interruption_cases(provider: &str) {
    use crate::auth::account_pool::{AccountPool, account_key};
    const BOUNDARY: &str = "JCODE_TEST_ACCOUNT_RENAME_BOUNDARY";
    const RENAMED: &str = "Interrupted Rename";
    if let Ok(boundary) = jcode_env::var(BOUNDARY) {
        let old = if provider == "claude" {
            claude::list_accounts().unwrap()[0].label.clone()
        } else {
            codex::list_accounts().unwrap()[0].label.clone()
        };
        if boundary == "before-policy" {
            std::process::exit(87);
        }
        crate::auth::account_pool::save_renamed_account(provider, &old, RENAMED, || {
            if boundary == "staged" {
                std::process::exit(87);
            }
            if provider == "claude" {
                let mut auth = claude::load_auth_file()?;
                auth.anthropic_accounts
                    .iter_mut()
                    .find(|account| account.label == old)
                    .unwrap()
                    .label = RENAMED.into();
                if auth.active_anthropic_account.as_deref() == Some(&old) {
                    auth.active_anthropic_account = Some(RENAMED.into());
                }
                claude::save_auth_file(&auth)?;
            } else {
                let mut auth = codex::load_auth_file()?;
                auth.openai_accounts
                    .iter_mut()
                    .find(|account| account.label == old)
                    .unwrap()
                    .label = RENAMED.into();
                if auth.active_openai_account.as_deref() == Some(&old) {
                    auth.active_openai_account = Some(RENAMED.into());
                }
                codex::save_auth_file(&auth)?;
            }
            assert_eq!(boundary, "committed");
            std::process::exit(87);
        })
        .unwrap();
        panic!("interruption boundary was not reached");
    }
    for boundary in ["before-policy", "staged", "committed"] {
        let _home = TestHome::new();
        let original = saved(provider, "consent-source");
        let expected = pin(provider, &original);
        let old = account_key(provider, Some(&original));
        let new = account_key(provider, Some(RENAMED));
        let mut pool = AccountPool {
            members: vec!["before".into(), old.clone(), "after".into()],
            excluded: vec![old.clone()],
            ..Default::default()
        };
        pool.set_priority(&old, 7);
        pool.save().unwrap();
        let output = jcode_env::command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("auth::account_pool::rename::tests::rename_interruption_{provider}"),
                "--nocapture",
            ])
            .env(BOUNDARY, boundary)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(87),
            "{boundary}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        let existing = if boundary == "committed" {
            RENAMED
        } else {
            &original
        };
        assert_eq!(resolve(provider, &expected), existing);
        assert_eq!(pin(provider, existing).record_id, expected.record_id);
        let key = account_key(provider, Some(existing));
        let pool = AccountPool::load();
        assert!(
            !pool.is_member(&key, true),
            "{provider}/{boundary}: excluded login became eligible"
        );
        assert_eq!(pool.priority(&key), 7);
        let visible = vec![
            ("before".into(), true),
            (key.clone(), true),
            ("after".into(), true),
        ];
        assert_eq!(
            pool.partition(&visible),
            (vec!["before", "after"], vec![key.as_str()])
        );
        if boundary == "staged" {
            assert!(pool.excluded.contains(&old));
            assert!(pool.excluded.contains(&new));
        }
    }
}

#[test]
fn rename_interruption_claude() {
    rename_interruption_cases("claude");
}

#[test]
fn rename_interruption_openai() {
    rename_interruption_cases("openai");
}

#[cfg(unix)]
fn post_commit_cleanup_failure_keeps_selection(provider: &'static str) {
    use crate::auth::account_pool::{AccountPool, account_key};
    use crate::auth::account_store;
    let _home = TestHome::new();
    let original = saved(provider, "cleanup-source");
    let expected = pin(provider, &original);
    account_store::set_runtime_active_override(provider, Some(original.clone()));
    let old = account_key(provider, Some(&original));
    let new = account_key(provider, Some("Cleanup Deferred"));
    let mut pool = AccountPool {
        excluded: vec![old.clone()],
        ..Default::default()
    };
    pool.set_priority(&old, 7);
    pool.save().unwrap();
    let home = crate::storage::jcode_dir().unwrap();
    let permissions = std::fs::metadata(&home).unwrap().permissions();
    let previous = jcode_env::var_os("JCODE_TEST_ACCOUNT_RENAME_CLEANUP_FAILURE");
    crate::env::set_var("JCODE_TEST_ACCOUNT_RENAME_CLEANUP_FAILURE", "1");
    let result = rename(provider, &original, "Cleanup Deferred");
    std::fs::set_permissions(&home, permissions).unwrap();
    match previous {
        Some(value) => crate::env::set_var("JCODE_TEST_ACCOUNT_RENAME_CLEANUP_FAILURE", value),
        None => crate::env::remove_var("JCODE_TEST_ACCOUNT_RENAME_CLEANUP_FAILURE"),
    }
    assert_eq!(resolve(provider, &expected), "Cleanup Deferred");
    assert_eq!(
        pin(provider, "Cleanup Deferred").record_id,
        expected.record_id
    );
    let pool = AccountPool::load();
    assert!(
        pool.excluded.contains(&old),
        "cleanup must actually have failed"
    );
    assert!(pool.excluded.contains(&new));
    assert!(!pool.is_member(&new, true));
    assert_eq!(pool.priority(&new), 7);
    assert!(
        result.is_ok(),
        "credential commit succeeded but rename returned {result:?}; selected={:?}",
        account_store::runtime_active_override(provider)
    );
    assert_eq!(
        account_store::runtime_active_override(provider).as_deref(),
        Some("Cleanup Deferred")
    );
}

#[cfg(unix)]
#[test]
fn post_commit_pool_cleanup_failure_keeps_claude_selection() {
    post_commit_cleanup_failure_keeps_selection("claude");
}

#[cfg(unix)]
#[test]
fn post_commit_pool_cleanup_failure_keeps_openai_selection() {
    post_commit_cleanup_failure_keeps_selection("openai");
}
