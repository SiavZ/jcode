// Purpose: Check lookup precedence, legacy keys, invisible boundaries and file-only credential updates.
// Invariants: Serialize environment changes, restore original values and isolate config writes under temporary homes.
// Outbound module/file tree:
// crates/jcode-provider-env/src/tests.rs
// ├── crates/jcode-core/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// └── external: tempfile [test]
use super::*;
use std::ffi::OsString;
use std::sync::{Mutex, MutexGuard};

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    _lock: MutexGuard<'static, ()>,
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl EnvGuard {
    fn new(keys: &[&'static str]) -> Self {
        let lock = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let saved = keys
            .iter()
            .map(|key| (*key, jcode_env::var_os(key)))
            .collect::<Vec<_>>();
        for key in keys {
            jcode_core::env::remove_var(key);
        }
        Self { _lock: lock, saved }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..) {
            match value {
                Some(value) => jcode_core::env::set_var(key, value),
                None => jcode_core::env::remove_var(key),
            }
        }
    }
}

#[test]
fn loads_api_key_from_env_before_config_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    let _guard = EnvGuard::new(&["JCODE_HOME", "JCODE_PROVIDER_ENV_TEST_KEY"]);
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    save_env_value_to_env_file(
        "JCODE_PROVIDER_ENV_TEST_KEY",
        "provider-env-test.env",
        Some("file-key"),
    )
    .expect("save file key");
    jcode_core::env::set_var("JCODE_PROVIDER_ENV_TEST_KEY", "env-key");

    assert_eq!(
        load_api_key_from_env_or_config("JCODE_PROVIDER_ENV_TEST_KEY", "provider-env-test.env")
            .as_deref(),
        Some("env-key")
    );
}

#[test]
fn loads_and_removes_values_from_sandboxed_config_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    let _guard = EnvGuard::new(&["JCODE_HOME", "JCODE_PROVIDER_ENV_TEST_VALUE"]);
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    save_env_value_to_env_file(
        "JCODE_PROVIDER_ENV_TEST_VALUE",
        "provider-env-test.env",
        Some("file-value"),
    )
    .expect("save file value");

    jcode_core::env::remove_var("JCODE_PROVIDER_ENV_TEST_VALUE");
    assert_eq!(
        load_env_value_from_env_or_config("JCODE_PROVIDER_ENV_TEST_VALUE", "provider-env-test.env")
            .as_deref(),
        Some("file-value")
    );

    save_env_value_to_env_file(
        "JCODE_PROVIDER_ENV_TEST_VALUE",
        "provider-env-test.env",
        None,
    )
    .expect("remove file value");
    assert_eq!(
        load_env_value_from_env_or_config("JCODE_PROVIDER_ENV_TEST_VALUE", "provider-env-test.env"),
        None
    );
}

#[test]
fn accepts_legacy_zai_key_for_zhipu() {
    let temp = tempfile::tempdir().expect("tempdir");
    let _guard = EnvGuard::new(&["JCODE_HOME", "ZHIPU_API_KEY", "ZAI_API_KEY"]);
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    save_env_value_to_env_file("ZAI_API_KEY", "zai.env", Some("legacy-zai-key"))
        .expect("save legacy key");
    jcode_core::env::remove_var("ZAI_API_KEY");

    assert_eq!(
        load_api_key_from_env_or_config("ZHIPU_API_KEY", "zai.env").as_deref(),
        Some("legacy-zai-key")
    );
}

#[test]
fn save_named_api_key_writes_file_without_poisoning_process_env() {
    let temp = tempfile::tempdir().expect("tempdir");
    let _guard = EnvGuard::new(&["JCODE_HOME", "TEST_NAMED_API_KEY"]);
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    save_named_api_key("test-named.env", "TEST_NAMED_API_KEY", "sk-live").expect("save key");

    assert_eq!(
        load_api_key_from_env_or_config("TEST_NAMED_API_KEY", "test-named.env").as_deref(),
        Some("sk-live"),
        "the env file must be the source of truth"
    );
    assert!(
        jcode_env::var_os("TEST_NAMED_API_KEY").is_none(),
        "saving must not poison the process env"
    );
}

/// The #1386 scenario end to end: a key pasted in `/login`, then corrected
/// by editing the env file, must take effect on the next lookup without a
/// restart.
#[test]
fn corrected_env_file_wins_after_a_saved_key() {
    let temp = tempfile::tempdir().expect("tempdir");
    let _guard = EnvGuard::new(&["JCODE_HOME", "TEST_CORRECTED_API_KEY"]);
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    save_named_api_key("test-corrected.env", "TEST_CORRECTED_API_KEY", "sk-wrong")
        .expect("save pasted key");
    let file_path = jcode_storage::app_config_dir()
        .expect("config dir")
        .join("test-corrected.env");
    jcode_storage::upsert_env_file_value(
        &file_path,
        "TEST_CORRECTED_API_KEY",
        Some("sk-corrected"),
    )
    .expect("edit env file");

    assert_eq!(
        load_api_key_from_env_or_config("TEST_CORRECTED_API_KEY", "test-corrected.env").as_deref(),
        Some("sk-corrected"),
        "an edited env file must not be shadowed by the earlier save"
    );
}

#[test]
fn sanitize_strips_unicode_invisible_characters() {
    // Zero-width space, BOM, NBSP, en space around the value.
    assert_eq!(
        sanitize_secret_value("\u{200B}sk-key123\u{FEFF}"),
        "sk-key123"
    );
    assert_eq!(sanitize_secret_value("\u{00A0}sk-key\u{2002}"), "sk-key");
    // Quotes plus invisible padding both stripped.
    assert_eq!(
        sanitize_secret_value("\u{FEFF}\"sk-quoted\"\u{200B}"),
        "sk-quoted"
    );
    // Interior characters are preserved.
    assert_eq!(
        sanitize_secret_value("sk-mid\u{200B}dle"),
        "sk-mid\u{200B}dle"
    );
    // Empty after sanitize.
    assert_eq!(sanitize_secret_value("\u{200B}\u{FEFF}"), "");
}

#[test]
fn loads_api_key_with_zero_width_space_from_config_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    let _guard = EnvGuard::new(&["JCODE_HOME", "JCODE_PROVIDER_FOO_API_KEY"]);
    jcode_core::env::set_var("JCODE_HOME", temp.path());

    // Write an env file with a U+200B zero-width space prefixed onto the key,
    // mirroring issue #376's reproduction.
    let config_dir = jcode_storage::app_config_dir().expect("config dir");
    std::fs::create_dir_all(&config_dir).expect("create config dir");
    std::fs::write(
        config_dir.join("provider-foo.env"),
        "JCODE_PROVIDER_FOO_API_KEY=\u{200B}sk-mykey123\n",
    )
    .expect("write env file");

    assert_eq!(
        load_api_key_from_env_or_config("JCODE_PROVIDER_FOO_API_KEY", "provider-foo.env")
            .as_deref(),
        Some("sk-mykey123")
    );
}

#[test]
fn loads_api_key_with_invisible_chars_from_env_var() {
    let temp = tempfile::tempdir().expect("tempdir");
    let _guard = EnvGuard::new(&["JCODE_HOME", "JCODE_PROVIDER_BAR_API_KEY"]);
    jcode_core::env::set_var("JCODE_HOME", temp.path());
    // NBSP + BOM padding around the env-provided key.
    jcode_core::env::set_var("JCODE_PROVIDER_BAR_API_KEY", "\u{00A0}sk-env-key\u{FEFF}");

    assert_eq!(
        load_api_key_from_env_or_config("JCODE_PROVIDER_BAR_API_KEY", "provider-bar.env")
            .as_deref(),
        Some("sk-env-key")
    );
}
