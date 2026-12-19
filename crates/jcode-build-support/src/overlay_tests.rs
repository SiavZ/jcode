// Purpose: Verify retention and auth gate behavior under logical environment overrides.
// Invariants: Isolate the inherited skip flag in a child test and check that the gate sees the configured search path.
// Outbound module/file tree:
// crates/jcode-build-support/src/overlay_tests.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/version_gc.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use jcode_env::EnvVarGuard;

#[test]
fn logical_retention_disable_preserves_all_versions() {
    tests::with_temp_jcode_home(|| {
        let _keep = EnvVarGuard::set(KEEP_VERSIONS_ENV, "0");
        let _idle_keep = EnvVarGuard::set(version_gc::KEEP_VERSIONS_ENV, "0");
        assert_eq!(keep_versions_setting(), None);
        let versions = builds_dir().unwrap().join("versions");
        for index in 0..5 {
            let version = versions.join(format!("old-{index}"));
            std::fs::create_dir_all(&version).unwrap();
            std::fs::write(version.join(binary_name()), b"private fixture").unwrap();
            std::fs::File::open(&version)
                .unwrap()
                .set_modified(std::time::SystemTime::UNIX_EPOCH)
                .unwrap();
        }
        prune_old_versions_after_install();
        prune_old_versions_on_idle();
        assert_eq!(std::fs::read_dir(&versions).unwrap().count(), 5);
        assert!(!builds_dir().unwrap().join("versions-prune.stamp").exists());
    });
}

#[cfg(unix)]
#[test]
fn logical_skip_removal_runs_gate_with_inherited_override() {
    const CHILD: &str = "JCODE_BUILD_OVERLAY_SKIP_CHILD";
    if jcode_env::var_os(CHILD).is_none() {
        let output = jcode_env::command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "overlay_tests::logical_skip_removal_runs_gate_with_inherited_override",
            ])
            .env(CHILD, "1")
            .env(SKIP_AUTH_GATE_ENV, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    tests::with_temp_jcode_home(|| {
        let _skip = EnvVarGuard::remove(SKIP_AUTH_GATE_ENV);
        let repo = tempfile::tempdir().unwrap();
        assert!(run_auth_regression_gate(repo.path()).is_err());
    });
}

#[cfg(unix)]
#[test]
fn gate_child_keeps_overlay_path_and_cargo_homes() {
    tests::with_temp_jcode_home(|| {
        let repo = tempfile::tempdir().unwrap();
        let scripts = repo.path().join("scripts");
        std::fs::create_dir(&scripts).unwrap();
        std::fs::write(
            scripts.join("check_auth_regressions.sh"),
            "printf '%s\\n' \"$PATH\" \"$HOME\" \"$CARGO_HOME\" > gate-env.txt\n",
        )
        .unwrap();
        let custom_bin = repo.path().join("custom-bin");
        let home = repo.path().join("logical-home");
        let cargo = repo.path().join("logical-cargo");
        let path = std::env::join_paths([
            custom_bin.as_path(),
            Path::new("/usr/bin"),
            Path::new("/bin"),
        ])
        .unwrap();
        let _path = EnvVarGuard::set("PATH", &path);
        let _home = EnvVarGuard::set("HOME", &home);
        let _cargo = EnvVarGuard::set("CARGO_HOME", &cargo);
        let _skip = EnvVarGuard::remove(SKIP_AUTH_GATE_ENV);
        let expected = vec![
            custom_bin,
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
            cargo.join("bin"),
            home.join(".cargo/bin"),
        ];
        let effective = path_with_cargo_bin_dirs().unwrap();
        assert_eq!(
            std::env::split_paths(&effective).collect::<Vec<_>>(),
            expected
        );
        run_auth_regression_gate(repo.path()).unwrap();
        let child = std::fs::read_to_string(repo.path().join("gate-env.txt")).unwrap();
        let lines = child.lines().collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                effective.to_str().unwrap(),
                home.to_str().unwrap(),
                cargo.to_str().unwrap()
            ]
        );
    });
}
