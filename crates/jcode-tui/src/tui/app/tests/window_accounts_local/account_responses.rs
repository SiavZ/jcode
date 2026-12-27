// Purpose: Apply account confirmations, rejections and independent moves in competing request orders.
// Invariants: Ignore stale replies without suppressing valid failover notices and clear pending requests on reconnect.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_responses.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_account/remote.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
use super::*;

/// Greptile "Remote rejection looks successful": remote /accounts switch,
/// default and failover change nothing until the server answers that request
/// id. An Error keeps the old display and is shown.
#[test]
fn remote_account_request_rejection_keeps_old_display() {
    with_temp_jcode_home(|| {
        let (first, second) = store_two_claude_accounts();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        app.replace_window_accounts(vec![claude_window(&first, false)]);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let window_label = |app: &App| app.window_account("claude").and_then(|w| w.label);

        // Switch rejected by the server (e.g. the daemon's store differs).
        let switch_id = remote.next_request_id_for_test();
        rt.block_on(app.execute_window_account_command_remote(
            super::super::auth::AccountCommand::UseInWindow {
                provider_id: "claude".to_string(),
                label: second.clone(),
            },
            &mut remote,
        ))
        .unwrap();
        assert_eq!(
            window_label(&app),
            Some(first.clone()),
            "not before the reply"
        );
        assert!(
            !app.display_messages().iter().any(|m| m
                .content
                .contains(&format!("This window now uses {second}"))),
            "no success announcement on send"
        );
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: switch_id,
                message: "pin refused".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert_eq!(
            window_label(&app),
            Some(first.clone()),
            "rejected: unchanged"
        );
        let last = app.display_messages().last().unwrap().content.clone();
        assert!(
            last.contains(&format!(
                "Could not switch this window to {second}: pin refused"
            )),
            "{last}"
        );
        assert!(
            !app.display_messages().iter().any(|m| m
                .content
                .contains(&format!("This window now uses {second}"))),
            "a rejected switch must not be announced"
        );

        // Failover toggle rejected, then accepted.
        let failover_id = remote.next_request_id_for_test();
        rt.block_on(app.execute_window_account_command_remote(
            super::super::auth::AccountCommand::Failover(
                super::super::auth::AccountFailoverMode::Off,
            ),
            &mut remote,
        ))
        .unwrap();
        assert_eq!(app.window_account_failover, None, "not before the reply");
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: failover_id,
                message: "session busy".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert_eq!(app.window_account_failover, None, "rejected: unchanged");
        assert!(
            app.display_messages()
                .last()
                .unwrap()
                .content
                .contains("Could not change account failover: session busy")
        );
        let failover_id = remote.next_request_id_for_test();
        rt.block_on(app.execute_window_account_command_remote(
            super::super::auth::AccountCommand::Failover(
                super::super::auth::AccountFailoverMode::Off,
            ),
            &mut remote,
        ))
        .unwrap();
        app.handle_server_event(
            crate::protocol::ServerEvent::Done { id: failover_id },
            &mut remote,
        );
        assert_eq!(app.window_account_failover, Some(false), "confirmed");

        // Default rejected.
        let default_id = remote.next_request_id_for_test();
        rt.block_on(app.execute_window_account_command_remote(
            super::super::auth::AccountCommand::SetDefault {
                provider_id: "claude".to_string(),
                label: second.clone(),
            },
            &mut remote,
        ))
        .unwrap();
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: default_id,
                message: "store locked".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert_eq!(window_label(&app), Some(first.clone()));
        assert!(
            !app.display_messages()
                .iter()
                .any(|m| m.content.contains(&format!("now use {second}"))),
            "a rejected default must not be announced"
        );
        assert!(
            app.display_messages()
                .last()
                .unwrap()
                .content
                .contains(&format!(
                    "Could not make {second} the default account: store locked"
                ))
        );
    });
}

/// A confirmed remote switch updates the window once the server answers.
#[test]
fn remote_account_switch_applies_on_done() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        app.replace_window_accounts(vec![claude_window("claude-otter", false)]);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let id = rt
            .block_on(remote.set_session_account("claude", Some("claude-fox")))
            .unwrap();
        app.pending_account_requests.insert(
            id,
            super::super::window_account::PendingAccountRequest::UseInWindow {
                family: "claude".to_string(),
                label: "claude-fox".to_string(),
            },
        );
        app.handle_server_event(
            crate::protocol::ServerEvent::SessionAccountChanged {
                provider: "claude".to_string(),
                label: Some("claude-fox".to_string()),
                pinned: true,
                is_default: false,
                home: None,
                reason: Some("this window now uses claude-fox".to_string()),
            },
            &mut remote,
        );
        app.handle_server_event(crate::protocol::ServerEvent::Done { id }, &mut remote);
        let window = app.window_account("claude").unwrap();
        assert_eq!(window.label.as_deref(), Some("claude-fox"));
        assert!(window.pinned);
        let announcements = app
            .display_messages()
            .iter()
            .filter(|m| m.content.contains("claude-fox"))
            .count();
        assert_eq!(announcements, 1, "announced once, on Done");
    });
}

fn pending_use(app: &mut App, id: u64, label: &str) {
    app.pending_account_requests.insert(
        id,
        super::super::window_account::PendingAccountRequest::UseInWindow {
            family: "claude".to_string(),
            label: label.to_string(),
        },
    );
}

fn account_changed(label: &str, reason: Option<&str>) -> crate::protocol::ServerEvent {
    crate::protocol::ServerEvent::SessionAccountChanged {
        provider: "claude".to_string(),
        label: Some(label.to_string()),
        pinned: true,
        is_default: false,
        home: None,
        reason: reason.map(str::to_string),
    }
}

/// Switch to fox then otter: a late Done for fox must not put fox back.
#[test]
fn stale_account_done_does_not_regress_display() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        app.replace_window_accounts(vec![claude_window("claude-owl", false)]);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        pending_use(&mut app, 1, "claude-fox");
        pending_use(&mut app, 2, "claude-otter");
        app.handle_server_event(account_changed("claude-fox", None), &mut remote);
        app.handle_server_event(account_changed("claude-otter", None), &mut remote);
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 2 }, &mut remote);
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 1 }, &mut remote);
        assert_eq!(
            app.window_account_label("claude").as_deref(),
            Some("claude-otter"),
            "stale Done regressed the badge"
        );
        let last = app.display_messages().last().unwrap().content.clone();
        assert!(
            !last.contains("now uses claude-fox"),
            "stale Done announced: {last}"
        );
    });
}

/// A pending request for fox must not hide an automatic move to otter.
#[test]
fn unrelated_pending_request_does_not_silence_failover() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        app.replace_window_accounts(vec![claude_window("claude-owl", true)]);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        pending_use(&mut app, 7, "claude-fox");
        app.handle_server_event(
            account_changed("claude-otter", Some("claude-owl is out of usage")),
            &mut remote,
        );
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.content.contains("moved from claude-owl to claude-otter")),
            "failover notice was suppressed"
        );
    });
}

/// A new connection drops requests the old one never answered.
#[test]
fn reconnect_clears_pending_account_requests() {
    let mut app = create_test_app();
    pending_use(&mut app, 3, "claude-fox");
    app.reset_account_requests_for_new_connection();
    assert!(app.pending_account_requests.is_empty());
}

/// Greptile r3 "Rejected switch hides confirmation": a rejected newer switch
/// must not supersede an older pending one that then succeeds.
#[test]
fn rejected_switch_does_not_hide_older_confirmation() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        app.replace_window_accounts(vec![claude_window("claude-otter", false)]);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        pending_use(&mut app, 1, "claude-fox");
        pending_use(&mut app, 2, "claude-bogus");
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 2,
                message: "no such account".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        app.handle_server_event(account_changed("claude-fox", None), &mut remote);
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 1 }, &mut remote);
        assert_eq!(
            app.window_account_label("claude").as_deref(),
            Some("claude-fox")
        );
        let messages: Vec<String> = app
            .display_messages()
            .iter()
            .map(|m| m.content.clone())
            .collect();
        let failed = messages
            .iter()
            .position(|m| m.contains("Could not switch this window to claude-bogus"))
            .expect("failure shown");
        assert!(
            messages[failed + 1..]
                .iter()
                .any(|m| m.contains("claude-fox")),
            "older switch success hidden after rejected newer switch: {messages:?}"
        );
    });
}

/// fox pending, a newer switch rejected, then the server moves the window to
/// otter on its own. The late fox Done must not put fox back or claim it.
#[test]
fn independent_move_beats_late_older_confirmation() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        app.replace_window_accounts(vec![claude_window("claude-owl", true)]);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        pending_use(&mut app, 1, "claude-fox");
        pending_use(&mut app, 2, "claude-bogus");
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 2,
                message: "no such account".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        app.handle_server_event(
            account_changed("claude-otter", Some("failover")),
            &mut remote,
        );
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 1 }, &mut remote);
        assert_eq!(
            app.window_account_label("claude").as_deref(),
            Some("claude-otter"),
            "late Done overwrote the server's move"
        );
        let last = app.display_messages().last().unwrap().content.clone();
        assert!(
            !last.contains("now uses claude-fox"),
            "late Done announced fox: {last}"
        );
    });
}

/// fox queued during a turn, the turn fails over to otter, then the server
/// applies fox at turn end. The fox Done confirms the user's choice.
#[test]
fn queued_switch_after_failover_still_confirms() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        app.replace_window_accounts(vec![claude_window("claude-owl", true)]);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        pending_use(&mut app, 1, "claude-fox");
        app.handle_server_event(
            account_changed("claude-otter", Some("failover")),
            &mut remote,
        );
        app.handle_server_event(account_changed("claude-fox", None), &mut remote);
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 1 }, &mut remote);
        assert_eq!(
            app.window_account_label("claude").as_deref(),
            Some("claude-fox")
        );
        let last = app.display_messages().last().unwrap().content.clone();
        assert!(
            last.contains("now uses claude-fox") && !last.contains('⚡'),
            "queued switch not confirmed: {last}"
        );
    });
}

#[test]
fn automatic_move_onto_overtaken_request_is_explained() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        app.replace_window_accounts(vec![claude_window("claude-owl", true)]);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        pending_use(&mut app, 1, "claude-fox");
        app.handle_server_event(
            account_changed("claude-otter", Some("failover")),
            &mut remote,
        );
        app.handle_server_event(
            account_changed("claude-fox", Some("claude-otter is out of usage")),
            &mut remote,
        );
        let last = app.display_messages().last().unwrap().content.clone();
        assert!(
            last.contains('⚡') && last.contains("claude-otter is out of usage"),
            "automatic move to fox not explained: {last}"
        );
        app.handle_server_event(crate::protocol::ServerEvent::Done { id: 1 }, &mut remote);
        assert_eq!(
            app.window_account_label("claude").as_deref(),
            Some("claude-fox")
        );
        let last = app.display_messages().last().unwrap().content.clone();
        assert!(
            !last.contains("otter") || last.contains("out of usage"),
            "contradicts badge: {last}"
        );
    });
}
