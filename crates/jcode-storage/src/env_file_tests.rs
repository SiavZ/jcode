// Purpose: Verify thread-local pin scope, test home isolation, environment-file validation and stamp updates.
// Invariants: Restore the environment after locked overrides and require the write guard to fire before any real-home directory is created.
// Outbound module/file tree:
// crates/jcode-storage/src/env_file_tests.rs
// ├── crates/jcode-core/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn test_process_cannot_write_into_the_real_jcode_home() {
    assert!(is_test_process(), "cargo test harness must be detected");
    let Some(home) = passwd_home_dir() else {
        return;
    };
    let probe = home
        .join(".jcode")
        .join(format!("test-write-guard-probe-{}", std::process::id()));
    let target = probe.join("auth.json");
    assert!(std::panic::catch_unwind(|| write_json_secret(&target, &1)).is_err());
    assert!(
        !probe.exists(),
        "the guard must trip before creating anything"
    );

    let temp = tempfile::tempdir().expect("temp dir");
    write_json(&temp.path().join("ok.json"), &1).expect("sandboxed writes still work");
}

#[test]
fn jcode_dir_pin_survives_jcode_home_changes_on_its_thread() {
    let _guard = crate::test_jcode_home_lock();
    let temp = tempfile::tempdir().expect("temp dir");
    let (pinned, pin) = pin_jcode_dir().expect("pin");
    let previous = jcode_env::var_os("JCODE_HOME");
    jcode_core::env::set_var("JCODE_HOME", temp.path());
    let during = jcode_dir().expect("pinned dir");
    drop(pin);
    let after = jcode_dir().expect("unpinned dir");
    match previous {
        Some(value) => jcode_core::env::set_var("JCODE_HOME", value),
        None => jcode_core::env::remove_var("JCODE_HOME"),
    }
    assert_eq!(during, pinned);
    assert_eq!(after, temp.path());
}

#[test]
fn explicit_pin_overrides_outer_pins_and_unpins_out_of_order() {
    let (a, b) = (PathBuf::from("/pin-a"), PathBuf::from("/pin-b"));
    let outer = pin_jcode_dir_to(a.clone());
    let inner = pin_jcode_dir_to(b.clone());
    assert_eq!(jcode_dir().unwrap(), b);
    assert_eq!(app_config_dir().unwrap(), b.join("config/jcode"));
    assert_eq!(
        pin_jcode_dir().unwrap().0,
        b,
        "a resolving pin keeps the innermost"
    );
    drop(outer);
    assert_eq!(jcode_dir().unwrap(), b);
    assert!(jcode_dir_is_pinned());
    drop(inner);
    assert!(!jcode_dir_is_pinned());
    assert_ne!(jcode_dir().unwrap(), a);
}

#[test]
fn test_process_never_resolves_the_real_jcode_home() {
    let _guard = crate::test_jcode_home_lock();
    let previous = jcode_env::var_os("JCODE_HOME");
    let home = passwd_home_dir();
    // A container UID without a passwd record still needs a private fallback.
    #[cfg(unix)]
    let synthetic = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let _home = jcode_env::EnvVarGuard::set("HOME", home.as_deref().unwrap_or(synthetic.path()));
    let real = home.map(|home| home.join(".jcode"));
    let mut resolved = Vec::new();
    for value in [None, real.clone()] {
        match &value {
            Some(path) => jcode_core::env::set_var("JCODE_HOME", path),
            None => jcode_core::env::remove_var("JCODE_HOME"),
        }
        resolved.push((
            jcode_dir().expect("jcode dir"),
            user_home_path(".claude/.credentials.json").expect("user path"),
            app_config_dir().expect("config dir"),
            running_with_sandboxed_home(),
        ));
    }
    match previous {
        Some(value) => jcode_core::env::set_var("JCODE_HOME", value),
        None => jcode_core::env::remove_var("JCODE_HOME"),
    }

    let temp_home = test_process_jcode_home();
    assert!(temp_home.is_dir());
    assert!(!inside_real_jcode_home(temp_home));
    for (dir, user_path, config, sandboxed) in resolved {
        assert_eq!(&dir, temp_home);
        assert!(user_path.starts_with(temp_home.join("external")));
        assert!(config.starts_with(temp_home));
        assert!(sandboxed, "the keychain must stay off limits to tests");
        if let Some(real) = &real {
            assert!(!dir.starts_with(real));
        }
    }
}

#[test]
fn env_upsert_rejects_key_and_value_injection() {
    let temp = tempfile::tempdir().expect("temp dir");
    let path = temp.path().join("provider.env");

    assert!(upsert_env_file_value(&path, "SAFE_KEY", Some("safe-value")).is_ok());
    assert_eq!(
        std::fs::read_to_string(&path).expect("saved env"),
        "SAFE_KEY=safe-value\n"
    );
    assert!(upsert_env_file_value(&path, "SAFE_KEY\nINJECTED", Some("x")).is_err());
    assert!(upsert_env_file_value(&path, "SAFE_KEY", Some("x\nINJECTED=y")).is_err());
    assert!(upsert_env_file_value(&path, "BAD=KEY", Some("x")).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).expect("unchanged env"),
        "SAFE_KEY=safe-value\n"
    );
}

#[test]
fn touch_stamp_writes_non_empty_payload_and_updates_mtime() {
    let temp = tempfile::tempdir().expect("temp dir");
    let marker = temp.path().join("throttle.stamp");

    touch_stamp(&marker).expect("touch stamp");
    let data = std::fs::read(&marker).expect("read stamp");
    assert!(!data.is_empty(), "stamp payload must be non-empty");

    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(&marker)
        .and_then(|file| file.set_modified(past))
        .expect("backdate stamp");
    let old_mtime = std::fs::metadata(&marker)
        .and_then(|meta| meta.modified())
        .expect("old mtime");

    touch_stamp(&marker).expect("re-touch stamp");
    let new_mtime = std::fs::metadata(&marker)
        .and_then(|meta| meta.modified())
        .expect("new mtime");
    assert!(
        new_mtime > old_mtime,
        "expected mtime to advance after touch_stamp (old={old_mtime:?}, new={new_mtime:?})"
    );
}
