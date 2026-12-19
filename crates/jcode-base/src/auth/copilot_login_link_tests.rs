// Purpose: Exercise login while a config writer holds the lock or a symbolic link changes targets.
// Invariants: Preserve the link and reject stale or unsafe targets before replacing credentials.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot_login_link_tests.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot_login.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: std [test]
// └── external: toml [test]
//! Purpose: Copilot login commits against held config writers and linked config files.
//! Invariants: A login never replaces a newer config choice, a link, or its target's credentials.

use super::*;

#[test]
fn copilot_commit_waits_for_a_held_config_writer_and_never_replaces_its_choice() {
    let _guard = crate::storage::lock_test_env();
    for writer_saves in [false, true] {
        let _home = TestHome::new();
        let login = CopilotLogin::begin(Some("tenant.ghe.com")).unwrap();
        let mut held = crate::config::Config::lock_for_update().unwrap();
        let worker = std::thread::spawn(move || login.finish("gho_config_lock_fixture", "fixture"));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            !worker.is_finished(),
            "login crossed a held config transaction"
        );
        if writer_saves {
            held.provider.copilot_premium = Some("zero".into());
            held.save().unwrap();
        }
        drop(held);
        let finished = worker.join().unwrap();
        let cfg = crate::config::Config::load_strict().unwrap();
        if writer_saves {
            assert!(finished.is_err());
            assert_eq!(cfg.provider.copilot_premium.as_deref(), Some("zero"));
            assert_eq!(cfg.provider.copilot_enterprise_url, None);
            assert!(!saved_hosts_path().exists());
        } else {
            finished.unwrap();
            assert_eq!(
                cfg.provider.copilot_enterprise_url.as_deref(),
                Some("tenant.ghe.com")
            );
        }
    }
}

#[cfg(unix)]
fn linked_config() -> std::path::PathBuf {
    crate::config::Config::default().save().unwrap();
    let path = crate::config::Config::path().unwrap();
    let target = path.parent().unwrap().join("dotfiles/config.toml");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::rename(&path, &target).unwrap();
    std::os::unix::fs::symlink("dotfiles/config.toml", &path).unwrap();
    target
}

#[cfg(unix)]
#[test]
fn linked_config_login_updates_the_target_and_keeps_the_link() {
    let _guard = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let target = linked_config();
    CopilotLogin::begin(Some("tenant.ghe.com"))
        .unwrap()
        .finish("gho_link_fixture", "fixture")
        .unwrap();
    let path = crate::config::Config::path().unwrap();
    assert!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let saved: crate::config::Config =
        toml::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
    assert_eq!(
        saved.provider.copilot_enterprise_url.as_deref(),
        Some("tenant.ghe.com")
    );
}

#[cfg(unix)]
#[test]
fn linked_config_login_rejects_retargeting_even_when_contents_match() {
    let _guard = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let target = linked_config();
    save_github_token("gho_existing_link_fixture", "old").unwrap();
    let before_hosts = std::fs::read(saved_hosts_path()).unwrap();
    let before_config = std::fs::read(&target).unwrap();
    let login = CopilotLogin::begin(Some("tenant.ghe.com")).unwrap();
    let other = target.with_file_name("other.toml");
    std::fs::write(&other, &before_config).unwrap();
    let path = crate::config::Config::path().unwrap();
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    assert!(login.finish("gho_new_link_fixture", "new").is_err());
    assert_eq!(std::fs::read(&target).unwrap(), before_config);
    assert_eq!(std::fs::read(&other).unwrap(), before_config);
    assert_eq!(std::fs::read(saved_hosts_path()).unwrap(), before_hosts);
    assert_eq!(std::fs::read_link(path).unwrap(), other);
}

#[cfg(unix)]
#[test]
fn unsafe_config_links_fail_without_replacing_the_link_or_credentials() {
    let _guard = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let path = crate::config::Config::path().unwrap();
    save_github_token("gho_existing_link_fixture", "old").unwrap();
    std::fs::remove_file(&path).unwrap();
    let before = std::fs::read(saved_hosts_path()).unwrap();
    for destination in [
        std::path::PathBuf::from("missing-target"),
        path.clone(),
        path.parent().unwrap().to_path_buf(),
    ] {
        std::os::unix::fs::symlink(&destination, &path).unwrap();
        assert!(crate::config::Config::default().save().is_err());
        assert!(crate::config::Config::create_default_config_file().is_err());
        assert!(CopilotLogin::begin(Some("tenant.ghe.com")).is_err());
        assert_eq!(std::fs::read_link(&path).unwrap(), destination);
        assert_eq!(std::fs::read(saved_hosts_path()).unwrap(), before);
        std::fs::remove_file(&path).unwrap();
    }
    assert!(!path.parent().unwrap().join("missing-target").exists());
}
