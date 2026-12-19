// Purpose: Compare panel and image updates from catalog and authoritative history.
// Invariants: Retain restored media for catalog replies and clear obsolete media on authoritative replacement.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/history_panel_authority.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
use super::*;

fn check_history_panel_snapshot(authoritative: bool, session_changed: bool) {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.remote_session_id = Some("ses_panel_catalog".to_string());
    app.set_side_panel_snapshot(crate::side_panel::SidePanelSnapshot {
        focus_revision: 7,
        focused_page_id: Some("second".to_string()),
        pages: ["first", "second"]
            .into_iter()
            .map(|id| crate::side_panel::SidePanelPage {
                id: id.to_string(),
                title: id.to_string(),
                file_path: String::new(),
                format: crate::side_panel::SidePanelPageFormat::Markdown,
                pdf_data: None,
                source: crate::side_panel::SidePanelPageSource::Managed,
                content: format!("# {id}"),
                updated_at_ms: 1,
            })
            .collect(),
    });
    app.remote_side_pane_images = vec![crate::session::RenderedImage {
        media_type: "image/png".to_string(),
        data: "restored-image-payload".to_string(),
        label: Some("restored image".to_string()),
        source: crate::session::RenderedImageSource::UserInput,
        anchor: None,
        history_message_index: None,
    }];
    let panels_before = app.side_panel.clone();
    let images_before = app.remote_side_pane_images.clone();
    // Exercise the same-session refresh after the initial restore has completed.
    remote.mark_history_loaded();
    let session_id = if session_changed {
        "ses_other"
    } else {
        "ses_panel_catalog"
    };
    let mut event = delta_history_event(session_id, vec![], None);
    if let crate::protocol::ServerEvent::History {
        is_canary,
        provider_name,
        provider_model,
        available_models,
        ..
    } = &mut event
    {
        // False still counts as a present identity field on full History.
        *is_canary = authoritative.then_some(false);
        *provider_name = Some("openai".to_string());
        *provider_model = Some("gpt-5.4".to_string());
        *available_models = vec!["gpt-5.4".to_string()];
    }
    app.handle_server_event(event, &mut remote);
    assert_eq!(app.remote_provider_model.as_deref(), Some("gpt-5.4"));
    if authoritative || session_changed {
        assert!(app.side_panel.pages.is_empty());
        assert!(app.side_panel.focused_page_id.is_none());
        assert!(app.remote_side_pane_images.is_empty());
    } else {
        assert_eq!(app.side_panel, panels_before);
        assert_eq!(app.remote_side_pane_images, images_before);
    }
}

#[test]
fn test_catalog_history_preserves_restored_panels_and_images() {
    check_history_panel_snapshot(false, false);
}

#[test]
fn test_authoritative_same_session_history_clears_panels_and_images() {
    check_history_panel_snapshot(true, false);
}

#[test]
fn test_session_switch_history_clears_panels_and_images() {
    check_history_panel_snapshot(false, true);
}
