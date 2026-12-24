// Purpose: Check release installs, checksums and rollback in the script.
// Invariants: Downloads come from local fixtures.
// Outbound module/file tree:
// src/cli/cloud_managed_tests/shell/published_release.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── src/cli/cloud_managed/host_prepare.rs
// └── src/cli/cloud_managed_tests/shell.rs
use super::*;
use crate::cli::cloud_managed::host_prepare::shell_quote;

#[test]
fn latest_without_required_replace_capability_never_switches_backend() {
    let f = Fixture::new();
    f.installed(false);
    f.artifact(true, false, None);
    let payload = f.dir.path().join("payload");
    let candidate = binary("v0.99.123", true, false).replace(
        "cloud replace-receive --help') exit 0",
        "cloud replace-receive --help') exit 2",
    );
    executable(&payload.join("jcode-linux-x86_64.bin"), &candidate);
    assert!(
        jcode_env::command("tar")
            .arg("czf")
            .arg(f.dir.path().join("fixtures/jcode-linux-x86_64.tar.gz"))
            .arg("-C")
            .arg(&payload)
            .args([
                "jcode-linux-x86_64",
                "jcode-linux-x86_64.bin",
                "libssl.so.10"
            ])
            .status()
            .unwrap()
            .success()
    );
    f.checksum();
    let result = f.run(None);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("required protocol capabilities"));
    f.assert_old();
}

#[test]
fn published_release_upgrades_effective_cli_and_preserves_previous() {
    let f = Fixture::new();
    f.installed(false);
    f.artifact(true, false, None);
    let result = f.run(Some("v0.99.123"));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let target = std::fs::read_link(f.backend()).unwrap();
    assert!(target.is_file());
    assert!(
        std::fs::read_to_string(f.cli())
            .unwrap()
            .contains("preserved-host-config")
    );
    let backup = std::fs::read_dir(f.backend().parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("jcode.previous.")
        })
        .unwrap();
    assert!(std::fs::read_to_string(backup).unwrap().contains("v0.99.1"));
    assert!(target.with_file_name("libssl.so.10").exists());
    let downloads = std::fs::read_to_string(f.dir.path().join("downloads")).unwrap();
    assert!(downloads.contains("/v0.99.123/jcode-linux-x86_64.tar.gz"));
    // Exact version plus both capabilities makes subsequent runs idempotent.
    let result = f.run(Some("v0.99.123"));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("downloads")).unwrap(),
        downloads
    );
}

#[test]
fn published_policy_keeps_newer_capable_stable_releases() {
    for (version, upgrade) in [
        ("v0.99.123", false),
        ("v0.99.999", false),
        ("v0.100.0", false),
        ("v1.0.0", false),
        ("v0.99.99", true),
    ] {
        let f = Fixture::new();
        f.installed(true);
        executable(&f.backend(), &binary(version, true, false));
        f.artifact(true, false, None);
        let result = f.run(Some("v0.99.123"));
        assert!(
            result.status.success(),
            "{version}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(f.backend().is_symlink(), upgrade, "{version}");
        assert_eq!(
            f.dir.path().join("downloads").exists(),
            upgrade,
            "{version}"
        );
    }
}

#[test]
fn rejects_missing_credentials_wrong_checksum_and_unexpected_members() {
    for mode in [
        "credentials",
        "checksum",
        "duplicate-checksum",
        "members",
        "version",
        "symlink",
    ] {
        let f = Fixture::new();
        f.installed(true);
        f.artifact(
            mode != "credentials",
            false,
            (mode == "members").then_some("evil"),
        );
        if mode == "checksum" {
            std::fs::write(
                f.dir.path().join("fixtures/SHA256SUMS"),
                format!("{}  jcode-linux-x86_64.tar.gz\n", "0".repeat(64)),
            )
            .unwrap();
        }
        if mode == "duplicate-checksum" {
            let sums = f.dir.path().join("fixtures/SHA256SUMS");
            let original = std::fs::read_to_string(&sums).unwrap();
            std::fs::write(sums, original.repeat(2)).unwrap();
        }
        if mode == "symlink" {
            let payload = f.dir.path().join("payload");
            std::fs::remove_file(payload.join("libssl.so.10")).unwrap();
            std::os::unix::fs::symlink("/etc/passwd", payload.join("libssl.so.10")).unwrap();
            assert!(
                jcode_env::command("tar")
                    .arg("czf")
                    .arg(f.dir.path().join("fixtures/jcode-linux-x86_64.tar.gz"))
                    .arg("-C")
                    .arg(payload)
                    .args([
                        "jcode-linux-x86_64",
                        "jcode-linux-x86_64.bin",
                        "libssl.so.10"
                    ])
                    .status()
                    .unwrap()
                    .success()
            );
            f.checksum();
        }
        let result = f.run(Some(if mode == "version" {
            "v0.99.124"
        } else {
            "v0.99.123"
        }));
        assert!(!result.status.success(), "mode {mode}");
        f.assert_old();
    }
}

#[test]
fn failed_post_switch_verification_restores_previous_binary() {
    let f = Fixture::new();
    f.installed(true);
    f.artifact(true, true, None);
    let result = f.run(Some("v0.99.123"));
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("restored previous CLI"));
    f.assert_old();
}

#[test]
fn failed_effective_cli_verification_restores_relative_backend_symlink() {
    let f = Fixture::new();
    f.installed(true);
    let original = f.backend().with_file_name("original");
    std::fs::rename(f.backend(), &original).unwrap();
    std::os::unix::fs::symlink("original", f.backend()).unwrap();
    // A launcher no longer delegating to the managed backend must not be
    // silently replaced or leave the backend upgraded after verification.
    executable(&f.cli(), &binary("v0.99.1", true, false));
    f.artifact(true, false, None);
    let result = f.run(Some("v0.99.123"));
    assert!(!result.status.success());
    assert_eq!(
        std::fs::read_link(f.backend()).unwrap(),
        Path::new("original")
    );
    assert!(
        std::fs::read_to_string(original)
            .unwrap()
            .contains("v0.99.1")
    );
    assert!(
        std::fs::read_to_string(f.cli())
            .unwrap()
            .contains("v0.99.1")
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("restored previous CLI"));
}

#[test]
fn rollback_failure_retains_recovery_files_without_claiming_success() {
    let f = Fixture::new();
    f.installed(true);
    f.artifact(true, true, None);
    executable(
        &f.dir.path().join("mocks/mv"),
        r#"#!/bin/sh
case "$*" in *jcode.previous.*) exit 98 ;; esac
exec /usr/bin/mv "$@"
"#,
    );
    let result = f.run(Some("v0.99.123"));
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("rollback failed"));
    assert!(!stderr.contains("restored previous CLI"));
    let candidate = std::fs::read_link(f.backend()).unwrap();
    assert!(candidate.is_file());
    assert!(
        std::fs::read_dir(f.backend().parent().unwrap())
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("jcode.previous."))
    );
}

#[test]
fn home_shell_metacharacters_are_quoted_without_loss() {
    let value = "/home/a'b $(touch should-not-exist)";
    let result = jcode_env::command("sh")
        .arg("-c")
        .arg(format!("printf %s {}", shell_quote(value)))
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(String::from_utf8(result.stdout).unwrap(), value);
}
