// Purpose: Exercise nested locks, subprocess contention, unsafe paths, identity precedence and label migration.
// Invariants: Run the lock worker under its exact test name and require concurrent updates and surviving account names to persist.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_store/tests.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use std::collections::HashSet;

fn increment_store(home: &Path) {
    for _ in 0..40 {
        let outer = lock_store(home, "counter.json").unwrap();
        let inner = lock_store(home, "counter.json").unwrap();
        // Out-of-order destruction must also retain the process lock.
        drop(outer);
        let path = home.join("counter.json");
        let value: usize = std::fs::read_to_string(&path)
            .ok()
            .map(|s| s.parse().unwrap())
            .unwrap_or(0);
        std::thread::yield_now();
        std::fs::write(path, (value + 1).to_string()).unwrap();
        drop(inner);
    }
}

#[test]
fn store_lock_subprocess_worker() {
    if let Some(home) = jcode_env::var_os("JCODE_ACCOUNT_LOCK_TEST_HOME") {
        increment_store(Path::new(&home));
    }
}

#[test]
fn store_lock_serializes_threads_and_nested_transactions() {
    let home = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let home = home.path();
            scope.spawn(move || increment_store(home));
        }
    });
    assert_eq!(
        std::fs::read_to_string(home.path().join("counter.json")).unwrap(),
        "320"
    );
}

#[cfg(unix)]
#[test]
fn store_lock_serializes_process_transactions() {
    let home = tempfile::tempdir().unwrap();
    let mut children = (0..4)
        .map(|_| {
            jcode_env::command(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "auth::account_store::tests::store_lock_subprocess_worker",
                    "--nocapture",
                ])
                .env("JCODE_ACCOUNT_LOCK_TEST_HOME", home.path())
                .spawn()
                .unwrap()
        })
        .collect::<Vec<_>>();
    increment_store(home.path());
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    assert_eq!(
        std::fs::read_to_string(home.path().join("counter.json")).unwrap(),
        "200"
    );
}

#[test]
fn store_lock_provider_transactions_preserve_concurrent_accounts() {
    use crate::auth::{claude, codex};
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let home = sandbox.root();
            scope.spawn(move || {
                for index in 0..4 {
                    let identity = format!("worker-{worker}-{index}");
                    {
                        // Simulate a cloud transaction sharing the same lock.
                        let _guard = lock_store(home, "openai-auth.json").unwrap();
                        let account = serde_json::from_value(serde_json::json!({
                            "label": identity, "access_token": "old", "refresh_token": "refresh"
                        }))
                        .unwrap();
                        let label = codex::upsert_account(account).unwrap();
                        codex::update_account_tokens(&label, "new", "refresh", None, None, None)
                            .unwrap();
                        codex::update_account_profile(&label, Some(identity.clone())).unwrap();
                    }
                    {
                        let _guard = lock_store(home, "auth.json").unwrap();
                        let account = serde_json::from_value(serde_json::json!({
                            "label": identity, "access": "old", "refresh": "refresh", "expires": 0
                        }))
                        .unwrap();
                        let label = claude::upsert_account(account).unwrap();
                        claude::update_account_tokens(&label, "new", "refresh", 42).unwrap();
                        claude::update_account_profile(&label, Some(identity.clone())).unwrap();
                    }
                }
            });
        }
    });
    let openai = codex::list_accounts().unwrap();
    let claude = claude::list_accounts().unwrap();
    assert_eq!(openai.len(), 32);
    assert_eq!(claude.len(), 32);
    assert_eq!(
        openai
            .iter()
            .filter_map(|a| a.email.as_ref())
            .collect::<HashSet<_>>()
            .len(),
        32
    );
    assert_eq!(
        claude
            .iter()
            .filter_map(|a| a.email.as_ref())
            .collect::<HashSet<_>>()
            .len(),
        32
    );
    assert!(openai.iter().all(|a| a.access_token == "new"));
    assert!(claude.iter().all(|a| a.access == "new" && a.expires == 42));
}

/// A release wakes one waiter. When that one could not open the lock file, it
/// gave up without waking the next, which then waited forever for a free lock.
#[cfg(unix)]
#[test]
fn a_waiter_that_cannot_open_the_store_lets_the_next_one_try() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    let home = tempfile::tempdir().unwrap();
    let held = lock_store(home.path(), "auth.json").unwrap();
    let (done_tx, done) = std::sync::mpsc::channel();
    for _ in 0..2 {
        let (home, done_tx) = (home.path().to_path_buf(), done_tx.clone());
        std::thread::spawn(move || {
            done_tx
                .send(lock_store(&home, "auth.json").is_err())
                .unwrap();
        });
    }
    // The lock map, the holder and both waiters.
    while Arc::strong_count(&held.lock) < 4 {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(200));
    // Others may write here now, so nobody opens the store any more.
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    drop(held);
    for waiter in 1..=2 {
        let refused = done.recv_timeout(Duration::from_secs(30));
        assert_eq!(refused, Ok(true), "waiter {waiter}");
    }
}

#[test]
fn store_lock_rejects_invalid_names() {
    let home = tempfile::tempdir().unwrap();
    for name in [
        "",
        ".",
        "..",
        "../auth.json",
        "x/y",
        "x\\y",
        "/auth",
        "x\0y",
    ] {
        assert!(lock_store(home.path(), name).is_err(), "{name:?}");
    }
}

#[cfg(unix)]
#[test]
fn store_lock_rejects_unsafe_paths() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let home = tempfile::tempdir().unwrap();
    let target = home.path().join("target");
    std::fs::write(&target, "unchanged").unwrap();
    let path = home.path().join(".auth.json.lock");
    symlink(&target, &path).unwrap();
    assert!(lock_store(home.path(), "auth.json").is_err());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "unchanged");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(lock_store(home.path(), "auth.json").is_err());
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, "").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(lock_store(home.path(), "auth.json").is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::hard_link(&path, home.path().join("hardlink")).unwrap();
    assert!(lock_store(home.path(), "auth.json").is_err());
    let alias = home.path().join("alias");
    symlink(home.path(), &alias).unwrap();
    assert!(lock_store(&alias, "other.json").is_err());
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(lock_store(home.path(), "other.json").is_err());
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[derive(Clone)]
struct Account {
    label: String,
}

#[test]
fn relabel_accounts_canonicalizes_labels_and_active_label() {
    let mut accounts = vec![
        Account {
            label: "openai-1".to_string(),
        },
        Account {
            label: "openai-2".to_string(),
        },
    ];
    let mut active = Some("openai-2".to_string());

    let outcome = relabel_accounts(
        "openai",
        &mut accounts,
        &mut active,
        Some("openai-1".to_string()),
        |account| account.label.as_str(),
        |account, label| account.label = label,
    );

    assert!(outcome.changed);
    assert_eq!(accounts[0].label, "openai-otter");
    assert_eq!(accounts[1].label, "openai-fox");
    assert_eq!(active.as_deref(), Some("openai-fox"));
    assert_eq!(
        outcome.canonical_override_label.as_deref(),
        Some("openai-otter")
    );
}

#[test]
fn upsert_account_assigns_next_label_and_sets_initial_active() {
    let mut accounts = Vec::<Account>::new();
    let mut active = None;

    let label = upsert_account(
        "claude",
        &mut accounts,
        &mut active,
        Account {
            label: "ignored".to_string(),
        },
        |account| account.label.as_str(),
        |account, label| account.label = label,
    );

    assert_eq!(label, "claude-otter");
    assert_eq!(accounts[0].label, "claude-otter");
    assert_eq!(active.as_deref(), Some("claude-otter"));
}

#[test]
fn account_identity_prefers_email_then_id_then_refresh_hash() {
    assert_eq!(
        account_identity(Some("A@B.com"), Some("acct"), "rt").as_deref(),
        Some("a@b.com")
    );
    assert_eq!(
        account_identity(None, Some("acct"), "rt").as_deref(),
        Some("id:acct")
    );
    let hashed = account_identity(Some(" "), None, "refresh").unwrap();
    assert!(hashed.starts_with("rt:") && hashed.len() == 19, "{hashed}");
    assert_eq!(account_identity(None, None, ""), None);
}

#[test]
fn resolve_pin_uses_identity_and_rejects_other_subscription_at_label() {
    struct Acc(&'static str, Option<&'static str>);
    fn label(a: &Acc) -> &str {
        a.0
    }
    fn id(a: &Acc) -> Option<String> {
        a.1.map(String::from)
    }
    let accounts = vec![
        Acc("claude-otter", Some("fox@x")),
        Acc("claude-fox", Some("panda@x")),
        Acc("claude-panda", None),
    ];
    let pin = |l: &str, i: Option<&str>| crate::auth::AccountPin::new(l, i.map(String::from));

    // Identity moved to another label after relabel.
    assert_eq!(
        resolve_pin(
            &pin("claude-fox", Some("fox@x")),
            &accounts,
            label,
            id,
            |_| None
        )
        .as_deref(),
        Some("claude-otter")
    );
    // Identity gone and label now belongs to someone else.
    assert_eq!(
        resolve_pin(
            &pin("claude-fox", Some("gone@x")),
            &accounts,
            label,
            id,
            |_| None
        ),
        None
    );
    // Label holder has no identity: accepted.
    assert_eq!(
        resolve_pin(
            &pin("claude-panda", Some("gone@x")),
            &accounts,
            label,
            id,
            |_| None
        )
        .as_deref(),
        Some("claude-panda")
    );
    // Label-only pins resolve by label.
    assert_eq!(
        resolve_pin(&pin("claude-fox", None), &accounts, label, id, |_| None).as_deref(),
        Some("claude-fox")
    );
}

#[test]
fn account_labels_use_animals_and_stay_unique_after_the_named_pool() {
    assert_eq!(canonical_account_label("claude", 1), "claude-otter");
    assert_eq!(canonical_account_label("claude", 2), "claude-fox");
    assert_eq!(canonical_account_label("openai", 32), "openai-penguin");
    assert_eq!(canonical_account_label("openai", 33), "openai-animal-33");
}

#[test]
fn deleting_first_account_keeps_survivor_identity_and_allocates_unique_label() {
    for prefix in ["claude", "openai"] {
        let first = canonical_account_label(prefix, 1);
        let survivor = canonical_account_label(prefix, 2);
        let mut accounts = vec![
            Account { label: first },
            Account {
                label: survivor.clone(),
            },
        ];
        accounts.remove(0);
        let mut active = Some(survivor.clone());
        let outcome = relabel_accounts(
            prefix,
            &mut accounts,
            &mut active,
            Some(survivor.clone()),
            |account| &account.label,
            |account, label| account.label = label,
        );
        assert!(!outcome.changed);
        assert!(outcome.canonical_override_label.is_none());
        assert_eq!(accounts[0].label, survivor);
        assert_eq!(active.as_deref(), Some(survivor.as_str()));
        let next = next_account_label(
            prefix,
            accounts.iter().map(|account| account.label.as_str()),
        );
        assert_eq!(next, canonical_account_label(prefix, 3));
        assert_eq!(
            login_target_label(prefix, Some("new"), active.clone(), &accounts, |account| {
                &account.label
            }),
            next
        );
        let inserted = upsert_account(
            prefix,
            &mut accounts,
            &mut active,
            Account {
                label: "new".into(),
            },
            |account| &account.label,
            |account, label| account.label = label,
        );
        assert_eq!(inserted, next);
        assert_eq!(accounts[0].label, survivor);
        assert_ne!(accounts[0].label, accounts[1].label);
    }
}

#[test]
fn legacy_primary_aliases_migrate_without_renaming_named_accounts() {
    for alias in ["default", "main"] {
        let mut accounts = [alias, "work"].map(|label| Account {
            label: label.into(),
        });
        let mut active = Some(alias.into());
        let outcome = relabel_accounts(
            "openai",
            &mut accounts,
            &mut active,
            Some(alias.into()),
            |account| &account.label,
            |account, label| account.label = label,
        );
        assert!(outcome.changed);
        assert_eq!(accounts[0].label, "openai-otter");
        assert_eq!(accounts[1].label, "work");
        assert_eq!(active.as_deref(), Some("openai-otter"));
        assert_eq!(
            outcome.canonical_override_label.as_deref(),
            Some("openai-otter")
        );
    }
}

#[test]
fn numeric_migration_never_steals_existing_canonical_or_named_identity() {
    let mut accounts =
        ["claude-1", "claude-otter", "work", "claude-animal-33"].map(|label| Account {
            label: label.into(),
        });
    let mut active = Some("claude-1".into());
    let outcome = relabel_accounts(
        "claude",
        &mut accounts,
        &mut active,
        Some("claude-1".into()),
        |account| &account.label,
        |account, label| account.label = label,
    );
    assert!(outcome.changed);
    assert_eq!(accounts[0].label, "claude-animal-34");
    assert_eq!(accounts[1].label, "claude-otter");
    assert_eq!(accounts[2].label, "work");
    assert_eq!(accounts[3].label, "claude-animal-33");
    assert_eq!(active.as_deref(), Some("claude-animal-34"));
    assert_eq!(
        outcome.canonical_override_label.as_deref(),
        Some("claude-animal-34")
    );
    assert_eq!(
        next_account_label(
            "claude",
            accounts.iter().map(|account| account.label.as_str())
        ),
        "claude-animal-35"
    );
}
