// Purpose: Exercise source validation, canary choice, smoke connections, launcher paths and pruning with temporary homes.
// Invariants: Serialize home changes, use local Git fixtures and ensure a failed gate leaves the active build unchanged.
// Outbound module/file tree:
// crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-build-support/src/server_smoke.rs
// ├── crates/jcode-build-support/src/source_state.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/tests/activation.rs
// ├── crates/jcode-build-support/src/tests/reload.rs
// ├── crates/jcode-build-support/src/validation.rs
// ├── crates/jcode-build-support/src/version_gc.rs
// ├── crates/jcode-core/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: git [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/overlay_tests.rs
// ├── crates/jcode-build-support/src/prune/tests.rs
// ├── crates/jcode-build-support/src/publication/tests.rs
// ├── crates/jcode-build-support/src/publication/tests/processes.rs
// ├── crates/jcode-build-support/src/tests/activation.rs
// ├── crates/jcode-build-support/src/tests/reload.rs
// └── crates/jcode-build-support/src/version_gc.rs
use super::*;
#[cfg(unix)]
use crate::server_smoke::smoke_test_server_protocol;
use crate::validation::validate_dev_binary_source_metadata;
mod activation;
mod reload;

fn test_env_lock() -> std::sync::MutexGuard<'static, ()> {
    static ENV_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    ENV_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn with_temp_jcode_home<T>(f: impl FnOnce() -> T) -> T {
    let _guard = test_env_lock();
    let temp_home = tempfile::tempdir().expect("tempdir");
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", temp_home.path());
    f()
}

#[test]
fn daily_prune_retries_after_manifest_is_repaired() {
    with_temp_jcode_home(|| {
        let previous = jcode_env::var_os(version_gc::KEEP_VERSIONS_ENV);
        jcode_core::env::set_var(version_gc::KEEP_VERSIONS_ENV, "1");
        let dir = builds_dir().unwrap();
        let versions = dir.join("versions");
        std::fs::create_dir_all(&versions).unwrap();
        let manifest = manifest_path().unwrap();
        std::fs::write(&manifest, b"invalid manifest").unwrap();
        version_gc::prune_old_versions();
        assert!(!dir.join("versions-prune.stamp").exists());
        std::fs::write(&manifest, b"{}").unwrap();
        version_gc::prune_old_versions();
        // A repaired manifest cannot make an incomplete OS inventory safe.
        if !dir.join("versions-prune.stamp").exists() {
            assert!(dir.join(".store.lock").exists());
            assert_eq!(std::fs::read(&manifest).unwrap(), b"{}");
            assert_eq!(std::fs::read_dir(&versions).unwrap().count(), 0);
        }
        match previous {
            Some(value) => jcode_core::env::set_var(version_gc::KEEP_VERSIONS_ENV, value),
            None => jcode_core::env::remove_var(version_gc::KEEP_VERSIONS_ENV),
        }
    });
}

fn create_git_repo_fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(temp.path().join(".git")).expect("create .git dir");
    std::fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"jcode\"\nversion = \"0.0.0\"\n",
    )
    .expect("write Cargo.toml");
    jcode_env::command("git")
        .args(["init"])
        .current_dir(temp.path())
        .output()
        .expect("git init");
    jcode_env::command("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(temp.path())
        .output()
        .expect("git config email");
    jcode_env::command("git")
        .args(["config", "user.name", "Test User"])
        .current_dir(temp.path())
        .output()
        .expect("git config name");
    jcode_env::command("git")
        .args(["add", "Cargo.toml"])
        .current_dir(temp.path())
        .output()
        .expect("git add");
    jcode_env::command("git")
        .args(["commit", "-m", "init"])
        .current_dir(temp.path())
        .output()
        .expect("git commit");
    temp
}

fn source_state_fixture(short_hash: &str, fingerprint: &str) -> SourceState {
    SourceState {
        repo_scope: "repo-scope".to_string(),
        worktree_scope: "worktree-scope".to_string(),
        short_hash: short_hash.to_string(),
        full_hash: format!("{short_hash}-full"),
        dirty: true,
        fingerprint: fingerprint.to_string(),
        version_label: format!("{short_hash}-dirty-{}", &fingerprint[..12]),
        changed_paths: 1,
    }
}

#[test]
fn test_build_manifest_default() {
    let manifest = BuildManifest::default();
    assert!(manifest.stable.is_none());
    assert!(manifest.canary.is_none());
    assert!(manifest.history.is_empty());
}

#[test]
fn test_binary_version_hash_mismatch_rejects_publish_candidate() {
    let source = source_state_fixture("newhash", "123456789abcffff");
    let report = BinaryVersionReport {
        version: Some("v0.0.0-dev (oldhash, dirty)".to_string()),
        git_hash: Some("oldhash".to_string()),
    };

    let error = validate_binary_version_matches_source_report(&report, Path::new("jcode"), &source)
        .expect_err("mismatched git hash should be rejected");

    assert!(
        error
            .to_string()
            .contains("binary was built from git hash oldhash")
    );
    let pinned = BinaryVersionReport {
        git_hash: Some(source.full_hash.clone()),
        ..report
    };
    validate_binary_version_matches_source_report(&pinned, Path::new("jcode"), &source).unwrap();
}

#[test]
fn test_dev_binary_source_metadata_mismatch_rejects_publish_candidate() {
    let temp = tempfile::tempdir().expect("tempdir");
    let binary = temp.path().join(binary_name());
    std::fs::write(&binary, b"fake").expect("write fake binary");
    let source = source_state_fixture("abc1234", "1111111111112222");
    let stale_source = source_state_fixture("abc1234", "999999999999aaaa");
    write_dev_binary_source_metadata(&binary, &stale_source).expect("write metadata");

    let error = validate_dev_binary_source_metadata(&binary, &source)
        .expect_err("mismatched source metadata should be rejected");

    assert!(error.to_string().contains("source metadata"));
    assert!(error.to_string().contains("999999999999aaaa"));
}

#[cfg(unix)]
#[test]
fn test_smoke_test_server_protocol_uses_fresh_connection_after_ping() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    let temp = tempfile::tempdir().expect("tempdir");
    let socket_path = temp.path().join("smoke.sock");
    let listener = UnixListener::bind(&socket_path).expect("bind unix listener");

    let server = std::thread::spawn(move || {
        let (first, _) = listener.accept().expect("accept ping client");
        let mut first = BufReader::new(first);
        let mut line = String::new();
        first.read_line(&mut line).expect("read ping request");
        assert!(line.contains("\"type\":\"ping\""));
        first
            .get_mut()
            .write_all(b"{\"type\":\"pong\",\"id\":1}\n")
            .expect("write pong");

        let (second, _) = listener.accept().expect("accept subscribe client");
        let mut second = BufReader::new(second);
        line.clear();
        second.read_line(&mut line).expect("read subscribe request");
        assert!(line.contains("\"type\":\"subscribe\""));
        second
            .get_mut()
            .write_all(b"{\"type\":\"ack\",\"id\":2}\n")
            .expect("write subscribe ack");
    });

    smoke_test_server_protocol(&socket_path, "/tmp").expect("smoke test protocol succeeds");
    server.join().expect("server thread join");
}

#[test]
fn test_binary_choice_for_canary_session() {
    let manifest = BuildManifest {
        canary: Some("abc123".to_string()),
        canary_session: Some("session_test".to_string()),
        ..Default::default()
    };

    // Canary session should get canary binary
    match manifest.binary_for_session("session_test") {
        BinaryChoice::Canary(hash) => assert_eq!(hash, "abc123"),
        _ => panic!("Expected canary binary"),
    }

    // Other sessions should get stable (or current if no stable)
    match manifest.binary_for_session("other_session") {
        BinaryChoice::Current => {}
        _ => panic!("Expected current binary"),
    }
}

#[test]
fn test_find_repo_in_ancestors_walks_upward() {
    let temp = tempfile::tempdir().expect("tempdir");
    let repo = temp.path().join("jcode-repo");
    let nested = repo.join("a").join("b").join("c");

    std::fs::create_dir_all(repo.join(".git")).expect("create .git");
    std::fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"jcode\"\nversion = \"0.0.0\"\n",
    )
    .expect("write Cargo.toml");
    std::fs::create_dir_all(&nested).expect("create nested dirs");

    let found = find_repo_in_ancestors(&nested).expect("repo should be found");
    assert_eq!(found, repo);
}

#[test]
fn test_client_update_candidate_prefers_dev_binary_for_selfdev() {
    let _guard = test_env_lock();
    let temp_home = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    jcode_core::env::set_var("JCODE_HOME", temp_home.path());

    let version = "test-current";
    let version_binary =
        install_binary_at_version(std::env::current_exe().as_ref().unwrap(), version)
            .expect("install test version");
    update_current_symlink(version).expect("update current symlink");

    let candidate = client_update_candidate(true).expect("expected selfdev candidate");
    assert_eq!(candidate.1, "current");
    assert_eq!(
        std::fs::canonicalize(candidate.0).expect("canonical candidate"),
        std::fs::canonicalize(version_binary).expect("canonical version binary")
    );

    if let Some(prev_home) = prev_home {
        jcode_core::env::set_var("JCODE_HOME", prev_home);
    } else {
        jcode_core::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn launcher_dir_uses_sandbox_bin_when_jcode_home_is_set() {
    with_temp_jcode_home(|| {
        let launcher_dir = launcher_dir().expect("launcher dir");
        let expected = storage::jcode_dir().expect("jcode dir").join("bin");
        assert_eq!(launcher_dir, expected);
    });
}

#[test]
fn update_launcher_symlink_stays_inside_sandbox_home() {
    with_temp_jcode_home(|| {
        let version = "sandbox-current";
        let version_binary =
            install_binary_at_version(std::env::current_exe().as_ref().unwrap(), version)
                .expect("install test version");
        update_current_symlink(version).expect("update current symlink");

        let launcher = update_launcher_symlink_to_current().expect("update launcher");
        let expected_launcher = storage::jcode_dir()
            .expect("jcode dir")
            .join("bin")
            .join(binary_name());
        assert_eq!(launcher, expected_launcher);
        assert_eq!(
            std::fs::canonicalize(&launcher).expect("canonical launcher"),
            std::fs::canonicalize(version_binary).expect("canonical version binary")
        );
    });
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn idle_prune_keeps_a_running_binary_installed_under_an_old_label() {
    with_temp_jcode_home(|| {
        let versions = builds_dir().unwrap().join("versions");
        let running_version = versions.join("old-running-link");
        std::fs::create_dir_all(&running_version).unwrap();
        let exe = std::env::current_exe().unwrap();
        let link = running_version.join(binary_name());
        // Cargo's target directory and the temporary build store may be on
        // separate mounts. Both link types must resolve to the running inode.
        match std::fs::hard_link(&exe, &link) {
            Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
                std::os::unix::fs::symlink(exe, link).unwrap()
            }
            result => result.unwrap(),
        }
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        std::fs::File::open(&running_version)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - day * 100)
            .unwrap();
        for i in 1..8u32 {
            let unused = versions.join(format!("unused-{i}"));
            std::fs::create_dir_all(&unused).unwrap();
            std::fs::write(unused.join(binary_name()), b"unused binary").unwrap();
            std::fs::File::open(&unused)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - day * (i + 1))
                .unwrap();
        }
        let previous_keep = jcode_env::var_os(KEEP_VERSIONS_ENV);
        jcode_core::env::set_var(KEEP_VERSIONS_ENV, "1");
        prune_old_versions_on_idle();
        if let Some(previous_keep) = previous_keep {
            jcode_core::env::set_var(KEEP_VERSIONS_ENV, previous_keep);
        } else {
            jcode_core::env::remove_var(KEEP_VERSIONS_ENV);
        }
        assert!(
            running_version.exists(),
            "idle pruning must retain live binaries"
        );
    });
}

#[test]
fn test_canary_status_serialization() {
    assert_eq!(
        serde_json::to_string(&CanaryStatus::Testing).unwrap(),
        "\"testing\""
    );
    assert_eq!(
        serde_json::to_string(&CanaryStatus::Passed).unwrap(),
        "\"passed\""
    );
}

#[test]
fn dirty_source_state_uses_fingerprint_in_version_label() {
    let repo = create_git_repo_fixture();
    std::fs::write(repo.path().join("notes.txt"), "dirty change\n").expect("write dirty file");

    let state = current_source_state(repo.path()).expect("source state");
    assert!(state.dirty);
    assert!(
        state
            .version_label
            .starts_with(&format!("{}-dirty-", state.short_hash))
    );
    assert!(state.version_label.len() > state.short_hash.len() + 7);
}

#[test]
fn detects_dynamic_loader_paths_and_ignores_real_jcode_binaries() {
    assert!(is_dynamic_loader_path(Path::new(
        "/data/data/com.termux/files/usr/glibc/lib/ld-linux-aarch64.so.1"
    )));
    assert!(is_dynamic_loader_path(Path::new(
        "/lib64/ld-linux-x86-64.so.2"
    )));
    assert!(is_dynamic_loader_path(Path::new(
        "/lib/ld-musl-aarch64.so.1"
    )));
    assert!(is_dynamic_loader_path(Path::new("/system/bin/linker64")));
    assert!(is_dynamic_loader_path(Path::new("/system/bin/linker")));
    assert!(!is_dynamic_loader_path(Path::new(
        "/data/data/com.termux/files/home/.jcode/builds/versions/1.0.1/jcode"
    )));
    assert!(!is_dynamic_loader_path(Path::new(
        "/home/user/.jcode/builds/versions/1.0.1/jcode-linux-x86_64.bin"
    )));
}

#[cfg(unix)]
#[test]
fn failing_auth_gate_leaves_current_build_untouched() {
    with_temp_jcode_home(|| {
        let _skip = jcode_env::EnvVarGuard::remove(SKIP_AUTH_GATE_ENV);
        let repo = tempfile::tempdir().expect("tempdir");
        let missing = run_auth_regression_gate(repo.path()).expect_err("no gate script");
        assert!(missing.is::<AuthGateFailed>(), "{missing:#}");
        assert!(
            missing
                .to_string()
                .contains("has no scripts/check_auth_regressions.sh"),
            "{missing:#}"
        );
        let scripts = repo.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(
            scripts.join("check_auth_regressions.sh"),
            "echo 'auth-gate: FAIL  jcode auth_never_again_'; exit 1\n",
        )
        .unwrap();
        let binary = release_binary_path(repo.path());
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, b"new build").unwrap();

        let error = install_local_release(repo.path()).expect_err("gate must refuse");
        assert!(error.is::<AuthGateFailed>(), "{error:#}");
        assert!(error.to_string().contains("auth_never_again_"), "{error:#}");
        assert!(!current_binary_path().unwrap().exists());
        assert!(!builds_dir().unwrap().join("versions").exists());

        let source = source_state_fixture("overlay-gate", "auth-gate-overlay-never-verified");
        {
            let _skip = jcode_env::EnvVarGuard::set(SKIP_AUTH_GATE_ENV, "1");
            assert!(run_auth_regression_gate(repo.path()).is_ok());
            run_auth_regression_gate_for_source(repo.path(), &source).unwrap();
        }
        assert!(run_auth_regression_gate_for_source(repo.path(), &source).is_err());
    });
}
