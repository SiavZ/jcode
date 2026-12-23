// Purpose: Check text and PNG paste completion before remote attachment and across session changes.
// Invariants: Accept only the originating client’s paste through first attachment, reject stale results after a switch and preserve newer notices.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/clipboard_paste_tests.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_guard.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: base64 [test]
use super::{App, ClipboardPasteCompleted, ClipboardPasteContent, ClipboardPasteKind};
use base64::{Engine, engine::general_purpose::STANDARD};

fn clipboard_text(app: &App, text: &str) -> ClipboardPasteCompleted {
    ClipboardPasteCompleted {
        session_id: super::active_clipboard_session_id(app),
        kind: ClipboardPasteKind::Smart,
        content: ClipboardPasteContent::Text(text.into()),
    }
}

#[test]
fn clipboard_text_before_remote_attach_is_client_specific() {
    let _guard = crate::storage::lock_test_env();
    let mut app = App::new_for_remote(None);
    let other = App::new_for_remote(None);

    app.set_status_notice(super::READING_CLIPBOARD);
    assert!(!app.handle_clipboard_paste_completed(clipboard_text(&other, "other client")));
    assert!(app.input.is_empty());
    assert!(app.status_notice.is_some());
    assert!(app.handle_clipboard_paste_completed(clipboard_text(&app, "own text")));
    assert_eq!(app.input, "own text");
    assert!(app.status_notice.is_none());

    let pending = clipboard_text(&app, " more");
    app.set_status_notice("Newer notice");
    assert!(app.handle_clipboard_paste_completed(pending));
    assert_eq!(app.status_notice.unwrap().0, "Newer notice");
}

#[test]
fn clipboard_png_before_remote_attach_adds_an_image() {
    let _guard = crate::storage::lock_test_env();
    let mut app = App::new_for_remote(None);
    let png = STANDARD.encode(super::tiny_png_bytes_for_test());
    let result = ClipboardPasteCompleted {
        session_id: super::active_clipboard_session_id(&app),
        kind: ClipboardPasteKind::Smart,
        content: ClipboardPasteContent::Image {
            media_type: "image/png".into(),
            base64_data: png.clone(),
        },
    };

    assert!(app.handle_clipboard_paste_completed(result));
    assert_eq!(app.input, "[image 1]");
    assert_eq!(app.pending_images, [("image/png".to_string(), png)]);
}

#[test]
fn clipboard_paste_survives_remote_attach_but_not_a_session_switch() {
    use crate::protocol::ServerEvent;
    use crate::tui::backend::ReplayRemoteState;

    if crate::tui::app::commands_dispatch::ssh_test_runs_in_child(
        "clipboard_paste_survives_remote_attach_but_not_a_session_switch",
    ) {
        return;
    }
    let mut app = App::new_for_remote(None);
    let mut remote = ReplayRemoteState::default();
    let session = |id: &str| ServerEvent::SessionId {
        session_id: id.into(),
    };
    let late = clipboard_text(&app, "late paste");
    let stale = clipboard_text(&app, "before attach");

    app.handle_server_event(session("first"), &mut remote);
    assert!(app.handle_clipboard_paste_completed(late));
    assert_eq!(app.input, "late paste");

    let attached = clipboard_text(&app, "from first session");
    app.handle_server_event(session("second"), &mut remote);
    assert!(!app.handle_clipboard_paste_completed(stale));
    assert!(!app.handle_clipboard_paste_completed(attached));
    assert_eq!(app.input, "late paste");
}
