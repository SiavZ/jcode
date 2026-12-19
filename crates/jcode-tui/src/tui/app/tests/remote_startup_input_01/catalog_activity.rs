// Purpose: Check runtime, login and catalog notifications during onboarding and ordinary use.
// Invariants: Update compact rows in place and keep onboarding activity out of chat history.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/catalog_activity.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_remote_runtime_activity_notification_renders_as_system_message() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "jcode".to_string(),
            from_name: Some("Jcode".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("auth_activity".to_string()),
                channel: None,
                tldr: None,
            },
            message: "**Auth Change Received**\n\nThe server is refreshing provider credentials."
                .to_string(),
        },
        &mut remote,
    );

    let last = app.display_messages.last().expect("display message");
    assert_eq!(last.role, "system");
    assert!(last.content.contains("Auth Change Received"));
    assert_eq!(
        app.status_notice(),
        Some("Auth Change Received".to_string())
    );
}

#[test]
fn test_remote_auth_activity_notification_is_status_only_during_onboarding() {
    let mut app = create_test_app();
    let mut flow = crate::tui::app::onboarding_flow::OnboardingFlow::begin();
    flow.phase = crate::tui::app::onboarding_flow::OnboardingPhase::Login { import: None };
    app.onboarding_flow = Some(flow);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "jcode".to_string(),
            from_name: Some("Jcode".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("auth_activity".to_string()),
                channel: None,
                tldr: None,
            },
            message: "**Auth Change Received**\n\nThe server is refreshing provider credentials."
                .to_string(),
        },
        &mut remote,
    );

    assert!(
        app.display_messages.is_empty(),
        "onboarding should keep auth runtime activity out of chat"
    );
    assert_eq!(
        app.status_notice(),
        Some("Auth Change Received".to_string())
    );
}

#[test]
fn test_remote_final_catalog_activity_is_two_lines_and_completes_model_setup() {
    let mut app = create_test_app();
    app.auth_catalog_refresh_pending = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let message = "**Model ready:** `gpt-5.6-sol`\nOpenAI catalog changed: models +14/-10, routes +24/-19/~3. Use `/model`.";

    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "jcode".to_string(),
            from_name: Some("Jcode".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("catalog_activity".to_string()),
                channel: None,
                tldr: None,
            },
            message: message.to_string(),
        },
        &mut remote,
    );

    assert!(!app.auth_catalog_refresh_pending);
    let last = app
        .display_messages
        .last()
        .expect("compact catalog message");
    assert_eq!(last.role, "system");
    assert_eq!(last.content.lines().count(), 2);
    assert_eq!(last.content, message);
}

#[test]
fn test_remote_auth_model_change_does_not_add_a_third_visible_line() {
    let mut app = create_test_app();
    app.auth_catalog_refresh_pending = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::ModelChanged {
            route_selection: None,
            context_window: None,
            id: 91,
            model: "gpt-5.6-sol".to_string(),
            provider_name: Some("OpenAI".to_string()),
            error: None,
            provider_oauth_email: None,
            provider_oauth_account_label: None,
            resolved_credential: None,
            reasoning_effort: None,
        },
        &mut remote,
    );

    assert_eq!(app.remote_provider_model.as_deref(), Some("gpt-5.6-sol"));
    assert!(app.display_messages.is_empty());
}

#[test]
fn test_remote_onboarding_catalog_activity_completes_model_setup_without_chat_noise() {
    let mut app = create_test_app();
    let mut flow = crate::tui::app::onboarding_flow::OnboardingFlow::begin();
    flow.phase = crate::tui::app::onboarding_flow::OnboardingPhase::Login { import: None };
    app.onboarding_flow = Some(flow);
    app.auth_catalog_refresh_pending = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "jcode".to_string(),
            from_name: Some("Jcode".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("catalog_activity".to_string()),
                channel: None,
                tldr: None,
            },
            message: "**Model ready:** `gpt-5.6-sol`\nOpenAI catalog changed: models +14/-10, routes +24/-19/~3. Use `/model`.".to_string(),
        },
        &mut remote,
    );

    assert!(!app.auth_catalog_refresh_pending);
    assert!(app.display_messages.is_empty());
}

#[test]
fn test_remote_catalog_activity_notification_upserts_compact_row() {
    let mut app = create_test_app();
    app.auth_catalog_refresh_pending = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    for message in [
        crate::message::format_model_refresh_progress_markdown(
            "Starting provider model catalog refresh",
            Some(5),
        ),
        crate::message::format_model_refresh_progress_markdown(
            "Waiting on provider APIs (2s elapsed)",
            Some(20),
        ),
    ] {
        app.handle_server_event(
            crate::protocol::ServerEvent::Notification {
                from_session: "jcode".to_string(),
                from_name: Some("Jcode".to_string()),
                notification_type: crate::protocol::NotificationType::Message {
                    scope: Some("catalog_activity".to_string()),
                    channel: None,
                    tldr: None,
                },
                message,
            },
            &mut remote,
        );
    }

    assert!(app.display_messages.is_empty());
    assert_eq!(app.background_task_rows_ref().len(), 1);
    assert!(app.auth_catalog_refresh_pending);
    assert_eq!(
        app.background_task_rows_ref()[0],
        crate::tui::BackgroundTaskRow {
            task_id: "refresh-model-list".to_string(),
            label: "Model list refresh".to_string(),
            percent: Some(20.0),
            status: crate::tui::BackgroundTaskRowStatus::Running,
            completed_at: None,
        }
    );
    let status = app.status_notice().expect("status notice");
    assert!(
        status.contains("Waiting on provider APIs (2s elapsed)"),
        "status should summarize latest catalog progress, got: {status}"
    );
}
