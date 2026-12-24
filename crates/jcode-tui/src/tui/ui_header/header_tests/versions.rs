// Purpose: Check the server and client version labels and the connection hint.
// Invariants: Cover matching, different and missing versions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/header_tests/versions.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/header_tests.rs
// └── crates/jcode-tui/src/tui/ui_header/persistent.rs
use super::*;

#[test]
fn version_display_candidates_compact_for_narrow_width() {
    let rendered = choose_header_candidate(8, version_display_candidates());
    // Version-agnostic: at width 8 only the bare minor semver fits.
    assert_eq!(rendered, semver_minor());
}

#[test]
fn persistent_header_labels_server_and_client_versions() {
    let mut app = create_test_app();
    app.set_remote_server_identity_for_tests(
        Some("blazing"),
        Some("🔥"),
        Some("v0.14.2-dev (old1234)"),
        Some("session_fox_1705012345678"),
    );

    let lines = rendered_header_lines(&app, 120);
    let server_line = lines
        .iter()
        .find(|line| line.contains("server:"))
        .expect("server line");
    let client_line = lines
        .iter()
        .find(|line| line.contains("client:"))
        .expect("client line");

    assert!(
        server_line.contains("server: Blazing 🔥 · v0.14.2-dev"),
        "server line should carry the server version: {server_line}"
    );
    let client_version = compact_version_label(jcode_build_meta::version());
    assert!(
        client_line.contains("client: Fox"),
        "client line should keep the session name: {client_line}"
    );
    assert!(
        client_line.contains(&format!("· {}", client_version)),
        "client line should carry the client version: {client_line}"
    );
}

#[test]
fn persistent_header_keeps_git_hash_when_semvers_match_but_builds_differ() {
    let mut app = create_test_app();
    let client_semver = compact_version_label(jcode_build_meta::version());
    let fake_server_version = format!("{} (0000000)", client_semver);
    app.set_remote_server_identity_for_tests(
        Some("blazing"),
        None,
        Some(&fake_server_version),
        Some("session_fox_1705012345678"),
    );

    let lines = rendered_header_lines(&app, 160);
    let server_line = lines
        .iter()
        .find(|line| line.contains("server:"))
        .expect("server line");
    let client_line = lines
        .iter()
        .find(|line| line.contains("client:"))
        .expect("client line");

    assert!(
        server_line.contains("(0000000)"),
        "same-semver mismatch should keep the server git hash: {server_line}"
    );
    assert!(
        client_line.contains(&format!("· {}", jcode_build_meta::version())),
        "same-semver mismatch should keep the client git hash: {client_line}"
    );
}

#[test]
fn persistent_header_omits_version_suffix_when_too_narrow() {
    let mut app = create_test_app();
    app.set_remote_server_identity_for_tests(
        Some("blazing"),
        Some("🔥"),
        Some("v0.14.2-dev (old1234)"),
        Some("session_fox_1705012345678"),
    );

    let lines = rendered_header_lines(&app, 18);
    let server_line = lines
        .iter()
        .find(|line| line.contains("server:"))
        .expect("server line");
    assert!(
        !server_line.contains("v0.14.2"),
        "narrow widths should drop the version suffix: {server_line}"
    );
}

#[test]
fn persistent_header_local_mode_has_no_version_labels() {
    let app = create_test_app();
    let lines = rendered_header_lines(&app, 120);
    assert!(
        !lines.iter().any(|line| line.contains("server:")),
        "local mode should not render a server line: {lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("client:") && line.contains(" · v")),
        "local mode client line should not carry a version label: {lines:?}"
    );
}

#[test]
fn persistent_header_client_line_shows_name_icon_with_connection_hint() {
    let mut app = create_test_app();
    app.set_remote_server_identity_for_tests(
        Some("blazing"),
        Some("🔥"),
        Some("v0.14.2-dev (old1234)"),
        Some("session_ram_1705012345678"),
    );
    app.set_connection_type_for_tests(Some("https/sse"));

    let lines = rendered_header_lines(&app, 120);
    let client_line = lines
        .iter()
        .find(|line| line.contains("client:"))
        .expect("client line");

    // The session name's own icon (ram -> 🐏) must be present rather than
    // being replaced by the connection icon.
    assert!(
        client_line.contains("client: Ram 🐏"),
        "client line should show the name icon: {client_line}"
    );
    // The connection icon is kept as a trailing hint, not a replacement.
    assert!(
        client_line.contains('🌐'),
        "client line should keep the connection hint icon: {client_line}"
    );
}

#[test]
fn persistent_header_client_line_has_no_connection_hint_when_unknown() {
    let mut app = create_test_app();
    app.set_remote_server_identity_for_tests(
        Some("blazing"),
        Some("🔥"),
        Some("v0.14.2-dev (old1234)"),
        Some("session_fox_1705012345678"),
    );
    app.set_connection_type_for_tests(None);

    let lines = rendered_header_lines(&app, 120);
    let client_line = lines
        .iter()
        .find(|line| line.contains("client:"))
        .expect("client line");

    assert!(
        client_line.contains("client: Fox 🦊"),
        "client line should show the name icon: {client_line}"
    );
    assert!(
        !client_line.contains('🌐') && !client_line.contains('🔌'),
        "client line should not carry a connection hint when unknown: {client_line}"
    );
}

#[test]
fn compact_version_label_strips_hash_suffix() {
    assert_eq!(
        compact_version_label("v0.25.19-dev (7e261bcc, dirty)"),
        "v0.25.19-dev"
    );
    assert_eq!(compact_version_label("v0.25.19 (abc1234)"), "v0.25.19");
    assert_eq!(compact_version_label(" v0.25.19 "), "v0.25.19");
}
