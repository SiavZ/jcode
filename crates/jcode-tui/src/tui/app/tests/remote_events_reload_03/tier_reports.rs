// Purpose: Check tier report deduplication, aliases and badge updates.
// Invariants: Reports cannot confirm an old request and an unsolicited default report stays quiet.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/tier_reports.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_service_tier_reported_deduplicates_and_does_not_confirm_old_request() {
    use crate::tui::TuiState;
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_remote = true;
    app.remote_service_tier = Some("ultrafast".to_string());
    app.remote_service_tier_confirmation_pending = true;
    let before = app.display_messages().len();
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierReported {
            requested: Some("priority".to_string()),
            tier: "priority".to_string(),
        },
        &mut remote,
    );
    assert_eq!(app.display_messages().len(), before);
    for _ in 0..2 {
        app.handle_server_event(
            crate::protocol::ServerEvent::ServiceTierReported {
                requested: Some("ultrafast".to_string()),
                tier: "default".to_string(),
            },
            &mut remote,
        );
    }
    assert_eq!(app.display_messages().len(), before + 1);
    assert_eq!(app.remote_service_tier.as_deref(), Some("ultrafast"));
    let badge = app.info_widget_data().service_tier.unwrap();
    assert_eq!(badge, "default ← Ultrafast");
    assert!(!badge.contains("applied"));
    assert!(!badge.split_whitespace().any(|word| word == "confirmed"));
    assert!(
        app.display_messages()
            .last()
            .unwrap()
            .content
            .contains("Requested ultrafast, but provider reports default")
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierReported {
            requested: Some("ultrafast".to_string()),
            tier: "ultrafast".to_string(),
        },
        &mut remote,
    );
    assert_eq!(app.display_messages().len(), before + 1);
    assert_eq!(
        app.info_widget_data().service_tier.as_deref(),
        Some("ultrafast")
    );
    assert_eq!(
        app.remote_reported_service_tier,
        Some((Some("ultrafast".into()), "ultrafast".into()))
    );
}

#[test]
fn test_service_tier_reported_match_notification_is_only_a_report() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.remote_service_tier = Some("ultrafast".into());
    app.remote_service_tier_confirmation_pending = true;
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierReported {
            requested: Some("ultrafast".into()),
            tier: "ultrafast".into(),
        },
        &mut remote,
    );
    let messages = app.display_messages();
    let message = &messages.last().unwrap().content;
    assert_eq!(message, "Provider reports service tier: ultrafast.");
    assert!(!message.contains("confirmed"));
    assert!(!message.contains("applied"));
}

#[test]
fn test_service_tier_reported_default_is_quiet_without_explicit_change() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let before = app.display_messages().len();
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierReported {
            requested: None,
            tier: "default".to_string(),
        },
        &mut remote,
    );
    assert_eq!(app.display_messages().len(), before);
}

#[test]
fn test_service_tier_reported_fast_alias_matches_and_badge_tracks_reports() {
    use crate::tui::TuiState;
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    app.is_remote = true;
    app.remote_service_tier = Some("fast".into());
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    assert_eq!(
        app.info_widget_data().service_tier.as_deref(),
        Some("Fast ?")
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierReported {
            requested: Some("priority".into()),
            tier: "default".into(),
        },
        &mut remote,
    );
    let badge = app.info_widget_data().service_tier.unwrap();
    assert_eq!(badge, "default ← Fast");
    assert!(!badge.contains("applied"));
    assert!(!badge.split_whitespace().any(|word| word == "confirmed"));
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierReported {
            requested: Some("priority".into()),
            tier: "priority".into(),
        },
        &mut remote,
    );
    assert_eq!(app.info_widget_data().service_tier.as_deref(), Some("fast"));
    app.remote_service_tier = None;
    app.remote_reported_service_tier = None;
    app.remote_service_tier_confirmation_pending = true;
    assert_eq!(
        app.info_widget_data().service_tier.as_deref(),
        Some("Standard ?")
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierReported {
            requested: None,
            tier: "default".into(),
        },
        &mut remote,
    );
    assert_eq!(app.info_widget_data().service_tier, None);
}
