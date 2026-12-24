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

#[test]
fn record_use_and_spend_roundtrip_under_jcode_home() {
    let _env_lock = lock_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());

    record_use("claude:oauth:claude-1");
    record_spend("claude:api-key", 0.25);
    record_spend("claude:api-key", 0.50);
    record_unpriced_spend("claude:api-key");

    let used = last_used_unix_secs("claude:oauth:claude-1").expect("last used recorded");
    assert!(now_unix_secs().saturating_sub(used) < 5);

    let spend = spend_snapshot("claude:api-key").expect("spend recorded");
    assert!((spend.day_usd - 0.75).abs() < 1e-9);
    assert!((spend.all_time_usd - 0.75).abs() < 1e-9);
    assert_eq!(spend.day_date, Local::now().date_naive().to_string());
    assert_eq!(spend.month, Local::now().format("%Y-%m").to_string());
    assert_eq!(spend.day_unpriced_requests, 1);
    assert_eq!(spend.month_unpriced_requests, 1);
    assert_eq!(spend.all_time_unpriced_requests, 1);
    // Spend also bumps recency.
    assert!(last_used_unix_secs("claude:api-key").is_some());

    // Even an immediate switch to another home cannot reuse the snapshot.
    {
        let other = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("JCODE_HOME", other.path());
        assert!(last_used_unix_secs("claude:api-key").is_none());
        assert!(spend_snapshot("claude:api-key").is_none());
        assert!(all_entries().is_empty());
        record_spend("claude:api-key", 1.0);
    }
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
    let spend = spend_snapshot(key).unwrap();
    for total in [spend.day_usd, spend.month_usd, spend.all_time_usd] {
        assert!((total - 0.296).abs() < 1e-9, "{total}");
    }
}

#[test]
fn activity_writer_child() {
    let Ok(worker) = jcode_env::var("JCODE_ACTIVITY_TEST_WRITER") else {
        return;
    };
    let _env_lock = lock_env();
    let _home = EnvVarGuard::set(
        "JCODE_HOME",
        jcode_env::var_os("JCODE_ACTIVITY_TEST_HOME").unwrap(),
    );
    for _ in 0..8 {
        record_use(&worker);
        record_spend("openai:api-key", 0.25);
        record_unpriced_spend("openai:api-key");
    }
}

#[test]
fn concurrent_processes_preserve_spend_and_recency_and_are_visible_immediately() {
    let _env_lock = lock_env();
    let dir = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", dir.path());
    record_spend("openai:api-key", 1.0);
    assert_eq!(spend_snapshot("openai:api-key").unwrap().all_time_usd, 1.0);
    let exe = std::env::current_exe().unwrap();
    let children: Vec<_> = (0..4)
        .map(|index| {
            jcode_env::command(&exe)
                .args(["--exact", "provider_activity::tests::activity_writer_child"])
                .env("JCODE_ACTIVITY_TEST_HOME", dir.path())
                .env("JCODE_ACTIVITY_TEST_WRITER", format!("worker-{index}"))
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    let spend = spend_snapshot("openai:api-key").unwrap();
    assert_eq!(spend.all_time_usd, 1.0 + 32.0 * 0.25);
    assert_eq!(spend.all_time_unpriced_requests, 32);
    assert_eq!(all_entries().len(), 5);
    assert!(
        all_entries()
            .iter()
            .all(|(_, entry)| entry.last_used_unix_secs.is_some())
    );
}

#[test]
fn failed_updates_preserve_the_ledger_and_do_not_cache_unwritten_spend() {
    let dir = tempfile::tempdir().unwrap();
    let _home = crate::storage::pin_jcode_dir_to(dir.path().to_owned());
    let path = ledger_path().unwrap();
    std::fs::write(&path, "broken").unwrap();
    assert!(update_store(&path, |_| true).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
    std::fs::remove_file(&path).unwrap();
    assert!(
        update_store(&path, |store| {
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
    assert!(all_entries().is_empty());
}

#[test]
fn record_spend_ignores_invalid_amounts() {
    let _env_lock = lock_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());

    record_spend("openai:api-key", 0.0);
    record_spend("openai:api-key", -1.0);
    record_spend("openai:api-key", f64::NAN);
    record_spend("openai:api-key", f64::INFINITY);
    record_unpriced_spend(" ");
    for key in ["openai:oauth:Work", "claude:oauth:Work"] {
        assert_eq!(source_key_for_provider_label(key, None), key);
        record_spend(key, 1.00);
        record_unpriced_spend(key);
    }
    assert!(all_entries().is_empty());
    record_spend("openai:api-key", 1e308);
    record_spend("openai:api-key", 1e308);
    assert_eq!(
        spend_snapshot("openai:api-key").unwrap().all_time_usd,
        1e308
    );
}

#[test]
fn rollover_resets_only_the_elapsed_local_windows() {
    let mut spend = ProviderSpend {
        day_date: "2026-12-30".into(),
        month: "2026-12".into(),
        day_usd: 1.0,
        month_usd: 2.0,
        all_time_usd: 3.0,
        day_unpriced_requests: 1,
        month_unpriced_requests: 2,
        all_time_unpriced_requests: 3,
    };
    roll_spend(&mut spend, NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
    assert_eq!((spend.day_usd, spend.day_unpriced_requests), (0.0, 0));
    assert_eq!((spend.month_usd, spend.month_unpriced_requests), (2.0, 2));
    roll_spend(&mut spend, NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
    assert_eq!(spend.day_date, "2027-01-01");
    assert_eq!(spend.month, "2027-01");
    assert_eq!((spend.month_usd, spend.month_unpriced_requests), (0.0, 0));
    assert_eq!(
        (spend.all_time_usd, spend.all_time_unpriced_requests),
        (3.0, 3)
    );
}

#[test]
fn bad_ledgers_are_not_replaced_and_legacy_backup_recovers_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("provider_activity.json");
    let backup = path.with_extension("bak");
    for corrupt in [
        "not JSON",
        "{}",
        r#"{"entries":{"test":{"spend":{"all_time_usd":-2}}}}"#,
    ] {
        fs::write(&path, corrupt).unwrap();
        assert!(update_store(&path, |_| true).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);
    }
    fs::write(&backup, "bad backup").unwrap();
    assert!(update_store(&path, |_| true).is_err());
    fs::write(
        &backup,
        r#"{"entries":{"test":{"spend":{"all_time_usd":2}}}}"#,
    )
    .unwrap();
    let stored = load_store(&path, false).unwrap();
    let spend = stored.entries["test"].spend.as_ref().unwrap();
    assert_eq!(
        (spend.all_time_usd, spend.all_time_unpriced_requests),
        (2.0, 0)
    );
    assert!(fs::read_to_string(&path).unwrap().contains("-2"));
    update_store(&path, |_| true).unwrap();
    assert!(parse_store(&fs::read(backup).unwrap()).is_ok());
    assert_eq!(
        parse_store(&fs::read(&path).unwrap())
            .unwrap()
            .entries
            .len(),
        1
    );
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

#[test]
fn native_api_probe_aliases_do_not_turn_into_compatible_charges() {
    for name in [
        "OpenAI",
        "OpenAI API",
        "OpenAI API key",
        "openai-api",
        "openai-compatible:openai-api",
    ] {
        assert_eq!(source_key_for_provider_label(name, None), "openai:api-key");
    }
    for name in [
        "Claude",
        "Anthropic",
        "Anthropic/Claude",
        "Anthropic API",
        "anthropic-api",
        "openai-compatible:anthropic-api",
    ] {
        assert_eq!(source_key_for_provider_label(name, None), "claude:api-key");
    }
    for (name, key) in [
        ("openai-compatible:openrouter", "openrouter"),
        ("Gemini API", "openai-compatible:gemini-api"),
        ("OpenAI Compatible", "openai-compatible:openai-compatible"),
        (
            "openai-compatible:my-openai-proxy",
            "openai-compatible:my-openai-proxy",
        ),
        (
            "openai-compatible:claude-via-proxy",
            "openai-compatible:claude-via-proxy",
        ),
        ("Azure OpenAI", "azure-openai"),
    ] {
        assert_eq!(source_key_for_provider_label(name, None), key);
    }
    assert_eq!(
        source_key_for_provider_label("OpenRouter", Some("openai-compatible:custom")),
        "openai-compatible:custom"
    );
}

#[test]
fn legacy_native_aliases_are_rolled_then_combined_in_the_read_only_view() {
    let _lock = lock_env();
    let dir = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", dir.path());
    let path = ledger_path().unwrap();
    fs::write(
        &path,
        r#"{"entries":{
            "openai-compatible:openai-api":{"last_used_unix_secs":1,"spend":{
              "day_date":"1999-12-01","day_usd":1,"month":"1999-12","month_usd":2,"all_time_usd":3}},
            "openai-compatible:custom":{"spend":{"all_time_usd":12}}
        }}"#,
    )
    .unwrap();
    record_spend("openai:api-key", 0.5);
    record_unpriced_spend("openai-compatible:openai-api");
    let saved = fs::read(&path).unwrap();
    assert_eq!(all_entries().len(), 2);
    for name in ["openai:api-key", "openai-compatible:openai-api"] {
        let spend = spend_snapshot(name).unwrap();
        assert_eq!(
            (spend.day_usd, spend.month_usd, spend.all_time_usd),
            (0.5, 0.5, 3.5)
        );
        assert_eq!(spend.all_time_unpriced_requests, 1);
        assert!(last_used_unix_secs(name).unwrap() > 1);
    }
    assert_eq!(
        spend_snapshot("openai-compatible:custom")
            .unwrap()
            .all_time_usd,
        12.0
    );
    assert_eq!(fs::read(path).unwrap(), saved);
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
    // A custom profile name keeps its case, as in the spend recorder's key.
    assert_eq!(
        source_key_for_provider_label("openai-compatible:MyProxy", None),
        profile_source_key("MyProxy")
    );
    assert_eq!(
        source_key_for_provider_label("OpenRouter", Some("openai-compatible:MyProxy")),
        profile_source_key("MyProxy")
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
