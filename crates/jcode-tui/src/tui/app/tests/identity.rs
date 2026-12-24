// Purpose: Verify that /id, /info and /version report client, session and server identity and that every help overlay command is in the native catalog.
// Invariants: The help overlay source is read as text only, and /id copies identity text without the copied-to-clipboard marker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/identity.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-protocol/src/command/native.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/ui_overlays/help/commands.rs
// └── external: std [test]
use super::*;

#[test]
fn id_command_is_offered_by_slash_autocomplete() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/id");
    assert!(
        suggestions.iter().any(|(name, _)| name == "/id"),
        "{suggestions:?}"
    );
}

#[test]
fn every_help_overlay_command_is_in_native_catalog() {
    // A handled command missing from the catalog is absent from autocomplete and help fallback.
    let catalog: std::collections::BTreeSet<_> =
        crate::protocol::command::native::native_command_names().collect();
    let advertised: Vec<&str> = include_str!("../../ui_overlays/help/commands.rs")
        .split("help_entry(")
        .skip(1)
        .filter_map(|call| call.trim_start().strip_prefix('"'))
        .filter_map(|literal| literal.split(['"', ' ']).next())
        .filter(|name| name.starts_with('/'))
        .collect();
    assert!(advertised.len() > 40, "{advertised:?}");
    let missing: Vec<_> = advertised
        .iter()
        .filter(|name| !catalog.contains(*name))
        .collect();
    assert!(
        missing.is_empty(),
        "missing from NATIVE_COMMANDS: {missing:?}"
    );
}

#[test]
fn help_overlay_lists_catch_up_commands_once() {
    let source = include_str!("../../ui_overlays/help/commands.rs");
    for command in ["\"/catchup", "\"/back"] {
        assert_eq!(source.matches(command).count(), 1, "{command}");
    }
}

#[test]
fn info_command_identifies_the_active_session() {
    let mut app = create_test_app();
    for remote in [false, true] {
        let (id, name) = crate::id::new_memorable_session_id();
        app.is_remote = remote;
        if remote {
            app.remote_session_id = Some(id.clone());
        } else {
            app.session.id = id.clone();
            app.session.short_name = Some(name.clone());
        }
        assert!(super::super::state_ui::handle_info_command(
            &mut app, "/info"
        ));
        let content = &app.display_messages().last().unwrap().content;
        assert!(
            content.contains(&format!("Session: {name} ({id})")),
            "{content}"
        );
    }
}

#[test]
fn id_command_shows_and_copies_server_client_and_session_identity() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_session_id = Some("session_fox_1732840000".to_string());
    app.remote_server_short_name = Some("blazing".to_string());
    app.remote_server_version = Some("v1.1.83-dev".to_string());

    super::super::helpers::capture_clipboard_for_tests();
    let handled = super::super::state_ui::handle_info_command(&mut app, "/id");
    let copied = super::super::helpers::captured_clipboard_for_tests();
    super::super::helpers::stop_capturing_clipboard_for_tests();

    assert!(handled);
    let content = app.display_messages().last().unwrap().content.clone();
    assert!(content.contains("client: fox"), "{content}");
    assert!(
        content.contains("session_id: session_fox_1732840000"),
        "{content}"
    );
    assert!(content.contains("server: blazing"), "{content}");
    assert!(content.contains("mode: remote/shared-server"), "{content}");
    assert!(content.contains("server_version: v1.1.83-dev"), "{content}");
    assert!(content.contains("(copied to clipboard)"), "{content}");

    let copied = copied.expect("expected /id to copy identity text to clipboard");
    assert!(copied.contains("client: fox"), "{copied}");
    assert!(
        copied.contains("session_id: session_fox_1732840000"),
        "{copied}"
    );
    assert!(copied.contains("server: blazing"), "{copied}");
    assert!(!copied.contains("(copied to clipboard)"), "{copied}");
}

#[test]
fn version_command_shows_remote_server_identity_and_update_status() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_server_short_name = Some("blazing".to_string());
    app.remote_server_icon = Some("🔥".to_string());
    app.remote_server_version = Some("v0.14.2-dev (old)".to_string());
    app.remote_server_has_update = Some(true);

    assert!(super::super::state_ui::handle_info_command(
        &mut app, "/version"
    ));
    let content = app.display_messages().last().unwrap().content.clone();
    assert!(content.contains("jcode client:"), "{content}");
    assert!(content.contains("mode: remote/shared-server"), "{content}");
    assert!(content.contains("server: 🔥 blazing"), "{content}");
    assert!(
        content.contains("server version: v0.14.2-dev (old)"),
        "{content}"
    );
    assert!(content.contains("reload recommended"), "{content}");
}
