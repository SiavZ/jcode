// Purpose: Check active-day boundaries, upgrade deduplication and updater token sanitization.
// Invariants: Verify normalized stage labels without exposing file paths.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tests/desktop_events.rs
// ├── crates/jcode-telemetry-core/src/desktop.rs
// ├── crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

pub(super) fn check_active_days() {
    let events = emitted_events();
    assert_eq!(events.len(), 1);
    let payload = &events[0];
    assert_eq!(payload["event"], "desktop_active");
    assert_eq!(payload["version"], "0.5.0");
    assert_eq!(payload["os"], std::env::consts::OS);
    assert!(payload["from_version"].is_null());
    assert!(payload["is_ci"].is_boolean());
    assert!(payload["schema_version"].is_number());
    desktop::record_desktop_active_on("0.5.0", "2026-10-11");
    assert_eq!(emitted_events().len(), 2);
}

pub(super) fn check_upgrades() {
    assert!(
        emitted_events()
            .iter()
            .all(|p| p["event"] != "desktop_upgrade")
    );
    desktop::record_desktop_active_on("0.6.0", "2026-10-10");
    let events = emitted_events();
    let upgrades: Vec<_> = events
        .iter()
        .filter(|p| p["event"] == "desktop_upgrade")
        .collect();
    assert_eq!(upgrades.len(), 1);
    assert_eq!(upgrades[0]["from_version"], "0.5.0");
    assert_eq!(upgrades[0]["version"], "0.6.0");
    assert_eq!(
        events
            .iter()
            .filter(|p| p["event"] == "desktop_active")
            .count(),
        2
    );
    desktop::record_desktop_active_on("0.6.0", "2026-10-11");
    assert_eq!(
        emitted_events()
            .iter()
            .filter(|p| p["event"] == "desktop_upgrade")
            .count(),
        1
    );
}

pub(super) fn assert_sanitized_tokens() {
    let events = emitted_events();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["event"], "desktop_update");
    assert_eq!(events[0]["version"], "0.6.0");
    assert_eq!(events[0]["from_version"], "0.5.0");
    assert_eq!(events[0]["install_kind"], "linux_managed");
    assert_eq!(events[0]["update_outcome"], "failure");
    assert_eq!(
        events[0]["update_failure_stage"],
        "verify_home_user_secret_path_failed"
    );
    let stage = events[1]["update_failure_stage"].as_str().unwrap();
    assert_eq!(stage.len(), 64);
    assert!(events[2]["update_failure_stage"].is_null());
    for value in ["Ünïcode/..", "a-b c", "___"] {
        let token = desktop::sanitize_token(value);
        assert!(token.len() <= 64);
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        );
    }
}

pub(super) fn record_updates(long: String) {
    record_desktop_update(
        "0.5.0",
        "0.6.0",
        "Linux Managed",
        "failure",
        Some("Verify: /home/user/secret path failed!"),
    );
    record_desktop_update("0.5.0", "0.6.0", "portable", "up_to_date", Some(&long));
    record_desktop_update("0.6.0", "0.6.0", "macos_sparkle", "success", None);
}
