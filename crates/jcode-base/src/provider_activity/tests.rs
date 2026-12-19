// Purpose: Check recency, call cost corrections, process contention and failed writes.
// Invariants: Use isolated paths and keep uncommitted spend out of cached totals.
// Outbound module/file tree:
// crates/jcode-base/src/provider_activity/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use std::ffi::OsString;

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    crate::storage::lock_test_env()
}

struct EnvVarGuard {
    key: &'static str,
    prev: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(prev) = &self.prev {
            crate::env::set_var(self.key, prev);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

fn clear_ledger_cache() {
    if let Ok(mut guard) = LEDGER.lock() {
        *guard = None;
    }
}

#[test]
fn record_use_and_spend_roundtrip_under_jcode_home() {
    let _env_lock = lock_env();
    clear_ledger_cache();
    let temp = tempfile::tempdir().expect("tempdir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());

    record_use("claude:oauth:claude-1");
    record_spend("claude:api-key", 0.25);
    record_spend("claude:api-key", 0.50);

    let used = last_used_unix_secs("claude:oauth:claude-1").expect("last used recorded");
    assert!(now_unix_secs().saturating_sub(used) < 5);

    let spend = spend_snapshot("claude:api-key").expect("spend recorded");
    assert!((spend.day_usd - 0.75).abs() < 1e-9);
    assert!((spend.all_time_usd - 0.75).abs() < 1e-9);
    // Spend also bumps recency.
    assert!(last_used_unix_secs("claude:api-key").is_some());

    // Persisted to disk, not just memory.
    clear_ledger_cache();
    let spend = spend_snapshot("claude:api-key").expect("spend reloaded from disk");
    assert!((spend.all_time_usd - 0.75).abs() < 1e-9);
}

#[test]
fn late_cache_details_replace_only_the_current_calls_spend() {
    let home = tempfile::tempdir().unwrap();
    let _pin = crate::storage::pin_jcode_dir_to(home.path().to_owned());
    let key = "openai:api-key";
    record_spend(key, 0.25);
    record_call_spend(key, [0.100, 0.046, 0.046, -1.0, f64::NAN]);
    record_call_spend(key, [0.100, 0.0]);
    clear_ledger_cache();
    let spend = spend_snapshot(key).unwrap();
    for total in [spend.day_usd, spend.month_usd, spend.all_time_usd] {
        assert!((total - 0.296).abs() < 1e-9, "{total}");
    }
}

#[test]
fn concurrent_processes_preserve_spend_and_recency() {
    if let Some(home) = jcode_env::var_os("JCODE_ACTIVITY_TEST_HOME") {
        let _home = crate::storage::pin_jcode_dir_to(home.into());
        record_use(&std::process::id().to_string());
        for _ in 0..15 {
            record_spend("shared", 0.25);
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let executable = std::env::current_exe().unwrap();
    let mut children = Vec::new();
    for _ in 0..4 {
        children.push(
            jcode_env::command(&executable)
                .args([
                    "--exact",
                    "provider_activity::tests::concurrent_processes_preserve_spend_and_recency",
                ])
                .env("JCODE_ACTIVITY_TEST_HOME", dir.path())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
    }
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    let store: ProviderActivityStore =
        crate::storage::read_json(&dir.path().join("provider_activity.json")).unwrap();
    assert_eq!(store.entries.len(), 5);
    assert_eq!(
        store.entries["shared"].spend.as_ref().unwrap().all_time_usd,
        15.0
    );
}

#[test]
fn failed_updates_preserve_the_ledger_and_do_not_cache_unwritten_spend() {
    let dir = tempfile::tempdir().unwrap();
    let _home = crate::storage::pin_jcode_dir_to(dir.path().to_owned());
    let path = ledger_path().unwrap();
    std::fs::write(&path, "broken").unwrap();
    assert!(with_fresh_store(|_| true).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
    std::fs::remove_file(&path).unwrap();
    assert!(
        with_fresh_store(|store| {
            store
                .entries
                .insert("unwritten".into(), ProviderActivityEntry::default());
            // Block replacement and the Windows rename to the backup path.
            std::fs::create_dir(&path).unwrap();
            std::fs::create_dir(path.with_extension("bak")).unwrap();
            true
        })
        .is_err()
    );
    std::fs::remove_dir(&path).unwrap();
    assert!(snapshot_entry("unwritten").is_none());
}

#[test]
fn record_spend_ignores_invalid_amounts() {
    let _env_lock = lock_env();
    clear_ledger_cache();
    let temp = tempfile::tempdir().expect("tempdir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());

    record_spend("openai:api-key", 0.0);
    record_spend("openai:api-key", -1.0);
    record_spend("openai:api-key", f64::NAN);
    assert!(spend_snapshot("openai:api-key").is_none());
}

#[test]
fn source_key_mapping_covers_known_providers() {
    assert_eq!(
        source_key_for_provider_label("DeepSeek", None),
        "openai-compatible:deepseek"
    );
    assert_eq!(
        source_key_for_provider_label("Moonshot AI", None),
        "openai-compatible:moonshotai"
    );
    assert_eq!(
        source_key_for_provider_label("OpenRouter", None),
        "openrouter"
    );
    assert_eq!(
        source_key_for_provider_label("OpenRouter", Some("deepseek")),
        "openai-compatible:deepseek"
    );
    assert_eq!(
        source_key_for_provider_label("Anthropic", None),
        "claude:api-key"
    );
    assert_eq!(
        source_key_for_provider_label("OpenAI", None),
        "openai:api-key"
    );
    assert_eq!(
        source_key_for_provider_label("Some Custom Endpoint", None),
        "some-custom-endpoint"
    );
}

/// A label can already *be* a ledger source key: the `History` payload
/// reports the session's provider key, which for a direct profile is
/// `openai-compatible:<id>`. That key must survive the mapping; otherwise
/// it falls through to `contains("openai")` and the spend is attributed to
/// `openai:api-key` instead of the profile that served the request (#1286).
#[test]
fn source_key_mapping_keeps_an_already_prefixed_profile_key() {
    assert_eq!(
        source_key_for_provider_label("openai-compatible:deepseek", None),
        "openai-compatible:deepseek"
    );
    assert_eq!(
        source_key_for_provider_label("OpenAI-Compatible:NVIDIA-NIM", None),
        "openai-compatible:nvidia-nim"
    );
    // An empty profile id is not a profile key; it keeps the old fallback.
    assert_eq!(
        source_key_for_provider_label("openai-compatible:", None),
        "openai:api-key"
    );
}

#[test]
fn relative_age_formatting() {
    let now = now_unix_secs();
    assert_eq!(format_relative_age(now), "just now");
    assert_eq!(format_relative_age(now - 120), "2m ago");
    assert_eq!(format_relative_age(now - 3_600), "1h ago");
    assert_eq!(format_relative_age(now - 2 * 86_400), "2d ago");
}
