// Purpose: Check how the script keeps, uploads and rolls back development builds.
// Invariants: Downloads come from local fixtures.
// Outbound module/file tree:
// src/cli/cloud_managed_tests/shell/development_candidate.rs
// ├── external: std [test]
// └── src/cli/cloud_managed_tests/shell.rs
use super::*;

#[test]
fn managed_policy_keeps_capable_runtime_despite_newer_client_release() {
    let f = Fixture::new();
    f.installed(true);
    executable(
        &f.dir.path().join("opt/runtime-update"),
        "#!/bin/sh\necho unexpected-policy-change >&2\nexit 98\n",
    );
    let result = f.run(Some("v99.0.0"));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    f.assert_old();
    assert!(!f.dir.path().join("downloads").exists());
}

#[test]
fn managed_policy_rejects_implicit_dev_upload_and_missing_capabilities() {
    let f = Fixture::new();
    f.installed(false);
    executable(
        &f.dir.path().join("opt/runtime-update"),
        "#!/bin/sh\n[ \"$1\" = check ] || exit 98\necho checked >> \"$HOME/policy-checks\"\n",
    );
    let result = f.run(None);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("selected cloud runtime lacks"));
    assert!(f.dir.path().join("policy-checks").exists());
    assert!(!f.dir.path().join("downloads").exists());
    let result = f.run_candidate(None, Some("jcode"));
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("explicitly select a compatible package")
    );
    f.assert_old();
}

#[test]
fn development_keeps_capable_cli_without_downloading() {
    let f = Fixture::new();
    f.installed(true);
    let result = f.run(None);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    f.assert_old();
    assert!(!f.dir.path().join("downloads").exists());
}

#[test]
fn development_candidate_is_probed_and_installed_without_a_release() {
    for capable in [true, false] {
        let f = Fixture::new();
        f.installed(false);
        let candidate = f.dir.path().join("native ' development");
        executable(&candidate, &binary("v0.99.256-dev", capable, false));
        let result = f.run_candidate(None, candidate.to_str());
        assert_eq!(
            result.status.success(),
            capable,
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!f.dir.path().join("downloads").exists());
        if capable {
            let installed = std::fs::read_link(f.backend()).unwrap();
            assert!(
                std::fs::read_to_string(installed)
                    .unwrap()
                    .contains("v0.99.256-dev")
            );
            // A second preflight uses capabilities, not equality with a
            // published version, so it does not upload/install again.
            assert!(f.run(None).status.success());
            assert!(!f.dir.path().join("downloads").exists());
        } else {
            f.assert_old();
        }
    }
}

#[test]
fn development_bundle_keeps_wrapper_binary_and_private_libraries_together() {
    let f = Fixture::new();
    f.installed(false);
    f.artifact(true, false, None);
    let candidate = f.dir.path().join("payload/jcode-linux-x86_64");
    let result = f.run_candidate(None, candidate.to_str());
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let installed = std::fs::read_link(f.backend()).unwrap();
    assert!(installed.with_extension("bin").is_file());
    assert!(installed.parent().unwrap().join("libssl.so.10").is_file());
    assert!(!f.dir.path().join("downloads").exists());
}

#[test]
fn development_candidate_rolls_back_when_effective_cli_is_broken() {
    let f = Fixture::new();
    f.installed(false);
    executable(&f.cli(), &binary("v0.99.0-dev", false, false));
    let candidate = f.dir.path().join("native-development");
    executable(&candidate, &binary("v0.99.256-dev", true, false));
    let result = f.run_candidate(None, candidate.to_str());
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("restored previous CLI"));
    assert!(!f.backend().is_symlink());
    assert!(
        std::fs::read_to_string(f.backend())
            .unwrap()
            .contains("v0.99.1")
    );
}

#[test]
fn development_upgrades_incompatible_cli_to_verified_latest() {
    let f = Fixture::new();
    f.installed(false);
    f.artifact(true, false, None);
    let result = f.run(None);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(f.backend().is_symlink());
    let downloads = std::fs::read_to_string(f.dir.path().join("downloads")).unwrap();
    assert!(downloads.contains("/releases/latest"));
    assert!(downloads.contains("/v0.99.123/jcode-linux-x86_64.tar.gz"));
    let result = f.run(None);
    assert!(result.status.success());
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("downloads")).unwrap(),
        downloads
    );
}

#[test]
fn development_rejects_invalid_latest_redirects_without_switching() {
    for latest in [
        "https://evil.example/releases/tag/v0.99.123",
        "https://github.com/1jehuang/jcode/releases/tag/v01.2.3",
        "https://github.com/1jehuang/jcode/releases/tag/v0.99.123\nv1.2.3",
        "https://github.com/1jehuang/jcode/releases/tag/v0.99.123-dev",
    ] {
        let f = Fixture::new();
        f.installed(false);
        std::fs::write(f.dir.path().join("latest-url"), latest).unwrap();
        let result = f.run(None);
        assert!(!result.status.success(), "{latest}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("JCODE_CLOUD_RELEASE"));
        f.assert_old();
    }
}

#[test]
fn missing_replace_or_group_capability_triggers_development_upgrade() {
    for command in ["replace-receive", "group-protocol"] {
        let f = Fixture::new();
        f.installed(true);
        let old = binary("v0.99.999", true, false).replace(
            &format!("cloud {command} --help') exit 0"),
            &format!("cloud {command} --help') exit 2"),
        );
        executable(&f.backend(), &old);
        f.artifact(true, false, None);
        let result = f.run(None);
        assert!(
            result.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(f.backend().is_symlink(), "{command}");
    }
}
