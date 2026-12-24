// Purpose: Check release selection and load the generated-script tests.
// Invariants: The script tests run on Linux x86_64 only.
// Outbound module/file tree:
// src/cli/cloud_managed_tests.rs
// ├── src/cli/cloud_managed/host_prepare.rs
// └── src/cli/cloud_managed_tests/shell.rs
//! Local-only execution of the exact generated shell, with downloaded artifacts
//! supplied by a fake curl. No network, cloud host or user installation is used.
use super::host_prepare::release_target;

#[test]
fn release_policy_is_exact_and_development_has_no_fallback() {
    assert_eq!(
        release_target(true, "0.99.123", None).unwrap().as_deref(),
        Some("v0.99.123")
    );
    assert_eq!(release_target(false, "0.99.123-dev", None).unwrap(), None);
    assert_eq!(
        release_target(false, "dev", Some("v1.2.3"))
            .unwrap()
            .as_deref(),
        Some("v1.2.3")
    );
    assert_eq!(
        release_target(true, "1.2.3", Some("2.3.4"))
            .unwrap()
            .as_deref(),
        Some("v2.3.4")
    );
    for bad in [
        "",
        "latest",
        "v1.2",
        "v1.2.3-dev",
        "v1.2.3/evil",
        "v1.2.3';id",
        " v1.2.3",
        "v01.2.3",
    ] {
        assert!(release_target(true, "1.2.3", Some(bad)).is_err(), "{bad}");
    }
}
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "cloud_managed_tests/shell.rs"]
mod shell;
