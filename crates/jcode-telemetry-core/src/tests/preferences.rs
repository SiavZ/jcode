// Purpose: Verify fresh-home status, opt-out precedence, CI overrides and one-time installation attribution.
// Invariants: Distinguish read-only status from ID creation and consume only valid conversion IDs.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tests/preferences.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// └── external: std [test]
use super::*;

pub(super) fn clear_ci_markers() {
    // Clear any inherited CI markers so the baseline is deterministic.
    for key in [
        "JCODE_CI",
        "CI",
        "CONTINUOUS_INTEGRATION",
        "BUILD_NUMBER",
        "GITHUB_ACTIONS",
        "BUILDKITE",
        "JENKINS_URL",
        "GITLAB_CI",
        "CIRCLECI",
        "TRAVIS",
        "TEAMCITY_VERSION",
        "TF_BUILD",
        "CODEBUILD_BUILD_ID",
        "DRONE",
        "APPVEYOR",
        "WOODPECKER",
        "BITBUCKET_BUILD_NUMBER",
        "NEXTEST",
        "JCODE_E2E_BIN",
    ] {
        jcode_core::env::remove_var(key);
    }
}

pub(super) fn check_ci_overrides() {
    jcode_core::env::set_var("CI", "true");
    assert!(
        is_ci(),
        "CI env var should mark the run as CI (gates install skip)"
    );
    jcode_core::env::remove_var("CI");
    assert!(!is_ci());

    jcode_core::env::set_var("JCODE_CI", "1");
    assert!(is_ci(), "explicit JCODE_CI=1 should mark any runtime as CI");
    jcode_core::env::remove_var("JCODE_CI");

    jcode_core::env::set_var("CI", "true");
    jcode_core::env::set_var("JCODE_CI", "0");
    assert!(
        !is_ci(),
        "explicit JCODE_CI=0 should override inherited provider markers"
    );
    jcode_core::env::remove_var("JCODE_CI");
    jcode_core::env::remove_var("CI");

    jcode_core::env::set_var("CI", "true");
    jcode_core::env::set_var("JCODE_CI", "invalid");
    assert!(
        is_ci(),
        "invalid explicit values should fall back to provider detection"
    );
    jcode_core::env::remove_var("JCODE_CI");
    jcode_core::env::remove_var("CI");

    // Vendor-specific markers count on their own: several providers never set
    // the generic `CI` variable, and those runners used to look like people.
    for key in [
        "TEAMCITY_VERSION",
        "TF_BUILD",
        "DRONE",
        "BITBUCKET_BUILD_NUMBER",
    ] {
        jcode_core::env::set_var(key, "1");
        assert!(is_ci(), "{key} should mark the run as CI");
        jcode_core::env::remove_var(key);
        assert!(!is_ci());
    }

    // Test harnesses are automation: they mint a throwaway id per process.
    jcode_core::env::set_var("NEXTEST", "1");
    assert!(is_ci(), "nextest runs should be tagged as automation");
    jcode_core::env::remove_var("NEXTEST");
}

pub(super) fn check_install_identity() {
    assert!(!install_recorded_for_id("id-a"));
    mark_install_recorded("id-a");
    assert!(install_recorded_for_id("id-a"));
    assert!(!install_recorded_for_id("id-b"));
}

pub(super) fn check_conversion_marker() {
    let path = install_conversion_id_path().expect("conversion path");
    write_private_file(&path, "11111111-2222-4333-8444-555555555555\n");
    assert_eq!(
        read_install_conversion_id().as_deref(),
        Some("11111111-2222-4333-8444-555555555555")
    );
    clear_install_conversion_id();
    assert_eq!(read_install_conversion_id(), None);

    write_private_file(&path, "not-a-conversion-id");
    assert_eq!(read_install_conversion_id(), None);
    assert!(!path.exists());

    assert!(install_conversion_id_is_fresh(std::time::SystemTime::now()));
    assert!(!install_conversion_id_is_fresh(
        std::time::SystemTime::now() - std::time::Duration::from_secs(91 * 24 * 60 * 60)
    ));
}

pub(super) fn check_attribution() {
    let id = get_or_create_id().expect("telemetry id");
    mark_install_recorded(&id);
    assert!(install_recorded_for_id(&id));
    assert!(read_install_conversion_id().is_none());
    assert!(!should_record_install_for_id(&id, None));

    let path = install_conversion_id_path().expect("conversion path");
    write_private_file(&path, "11111111-2222-4333-8444-555555555555\n");
    assert!(install_recorded_for_id(&id));
    let conversion_id = read_install_conversion_id();
    assert!(conversion_id.is_some());
    assert!(should_record_install_for_id(&id, conversion_id.as_deref()));
}

pub(super) fn check_disabled_install() {
    let path = install_conversion_id_path().expect("conversion path");
    write_private_file(&path, "11111111-2222-4333-8444-555555555555\n");

    jcode_core::env::set_var("JCODE_NO_TELEMETRY", "1");
    record_install_if_first_run();
    jcode_core::env::remove_var("JCODE_NO_TELEMETRY");
    assert!(!path.exists());
}

pub(super) fn check_fresh_status() {
    let snapshot = status();

    assert!(snapshot.enabled);
    assert_eq!(snapshot.opt_out_source, None);
    assert_eq!(snapshot.telemetry_id, None);
    assert!(!snapshot.content_sharing_enabled);
    assert!(!telemetry_id_path().expect("telemetry id path").exists());
}

pub(super) fn check_marker_status() {
    let snapshot = status();

    assert!(!snapshot.enabled);
    assert_eq!(
        snapshot.opt_out_source,
        Some(TelemetryOptOutSource::MarkerFile)
    );
}

pub(super) fn check_environment_status() {
    let snapshot = status();

    assert!(!snapshot.enabled);
    assert_eq!(
        snapshot.opt_out_source,
        Some(TelemetryOptOutSource::Environment)
    );
}
