// Purpose: Check automatic and explicit reload behavior, rewind priority and account-switch disconnects.
// Invariants: Apply history during a client handoff and preserve drafts when account switching is interrupted.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::{create_test_app, handle_server_event, process_remote_followups, startup_history};
use crate::protocol::{Request, ServerEvent};
use crate::tui::app::tui_lifecycle::remote_auto_server_reload;
use crate::tui::backend::RemoteConnection;
use crossterm::event::{KeyCode, KeyModifiers};
use tokio::io::AsyncReadExt;

fn update_history(session_id: &str) -> ServerEvent {
    let mut event = startup_history(session_id);
    if let ServerEvent::History {
        server_has_update,
        server_version,
        ..
    } = &mut event
    {
        *server_has_update = Some(true);
        // Avoid any release-channel repair side effects, including on RED.
        *server_version = Some("v0.1.0-dev (old-handoff)".to_string());
    }
    event
}

#[test]
fn client_reload_safety_handoff_applies_history_without_either_reload_queue() {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    // The old b6 pair and either independently recognized handoff marker.
    for (resuming, fast_start) in [(true, true), (false, true)] {
        let mut app = create_test_app();
        let session_id = app.session.id.clone();
        app.is_remote = true;
        app.resume_session_id = Some(session_id.clone());
        app.remote_session_id = Some(session_id.clone());
        app.auto_server_reload = remote_auto_server_reload(true, true, resuming, fast_start);
        let mut remote = RemoteConnection::dummy();

        // Reconnects receive another bootstrap. The captured policy must last
        // after the startup marker has been consumed, not just for one History.
        for _ in 0..2 {
            handle_server_event(&mut app, update_history(&session_id), &mut remote);
            assert!(
                remote.has_loaded_history(),
                "early deferral must be bypassed"
            );
            assert_eq!(app.remote_session_id.as_deref(), Some(session_id.as_str()));
            assert!(
                !app.pending_server_reload,
                "late update queue must be suppressed"
            );
            assert_eq!(app.server_auto_reload_attempts, 0);
            remote = RemoteConnection::dummy();
        }
    }
}

#[test]
fn client_reload_safety_disabled_config_applies_history_without_reload_queue() {
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    app.auto_server_reload = remote_auto_server_reload(false, true, false, false);
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut remote = RemoteConnection::dummy();

    handle_server_event(&mut app, update_history(&session_id), &mut remote);

    assert!(remote.has_loaded_history());
    assert_eq!(app.remote_session_id.as_deref(), Some(session_id.as_str()));
    assert!(!app.pending_server_reload);
}

#[test]
fn client_reload_safety_ordinary_startup_retains_history_reload_policy() {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    // A fresh launch and an ordinary --resume keep automatic updates enabled.
    for has_resume_target in [false, true] {
        let mut app = create_test_app();
        app.auto_server_reload = remote_auto_server_reload(true, has_resume_target, false, false);
        let mut remote = RemoteConnection::dummy();
        handle_server_event(&mut app, update_history("fresh-session"), &mut remote);
        assert!(!remote.has_loaded_history());
        assert!(app.pending_server_reload);
        assert_eq!(
            app.pending_reload_session_id.as_deref(),
            Some("fresh-session")
        );
    }
}

/// The daemon goes on when no build can be started. A client that deferred its
/// history for the reload must take it now, and must not wait for a restart.
#[test]
fn client_reload_safety_refused_reload_ends_the_wait_and_loads_history() {
    let mut app = create_test_app();
    app.auto_server_reload = true;
    app.client_binary_mtime = None;
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(async {
        let mut remote = RemoteConnection::dummy();
        let mut peer = remote.take_dummy_peer().expect("isolated socketpair peer");
        let backend = ratatui::backend::TestBackend::new(90, 20);
        let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
        let mut state = crate::tui::app::remote::RemoteRunState::default();
        handle_server_event(&mut app, update_history("fresh-session"), &mut remote);
        process_remote_followups(&mut app, &mut remote).await;
        assert!(!remote.has_loaded_history());

        for event in [
            ServerEvent::Reloading { new_socket: None },
            ServerEvent::ReloadProgress {
                step: "failed".into(),
                message: "no build can be started".into(),
                success: Some(false),
                output: None,
            },
        ] {
            crate::tui::app::remote::handle_remote_event(
                &mut app,
                &mut terminal,
                &mut remote,
                &mut state,
                crate::tui::backend::RemoteRead::Event(event),
            )
            .await
            .expect("reload event");
        }
        assert!(!state.server_reload_in_progress, "no restart is coming");
        // The answer still says that a newer build is installed.
        handle_server_event(&mut app, update_history("fresh-session"), &mut remote);
        assert!(remote.has_loaded_history(), "history was deferred again");

        drop(remote);
        let mut wire = String::new();
        peer.read_to_string(&mut wire).await.expect("closed peer");
        let requests: Vec<Request> = wire
            .lines()
            .map(|line| serde_json::from_str(line).expect("request"))
            .collect();
        assert!(
            matches!(
                requests[..],
                [Request::Reload { .. }, Request::GetHistory { .. }]
            ),
            "{wire}"
        );
    });
}

#[test]
fn client_reload_safety_pending_auto_reload_writes_no_request() {
    let mut app = create_test_app();
    app.auto_server_reload = remote_auto_server_reload(true, true, true, true);
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(async {
        // Also protect a pre-existing pending reload before History is loaded.
        for history_loaded in [false, true] {
            let mut remote = RemoteConnection::dummy();
            if history_loaded {
                remote.mark_history_loaded();
            }
            let mut peer = remote.take_dummy_peer().expect("isolated socketpair peer");
            app.pending_server_reload = true;
            process_remote_followups(&mut app, &mut remote).await;
            assert!(!app.pending_server_reload);
            assert_eq!(app.server_auto_reload_attempts, 0);
            drop(remote);
            let mut bytes = Vec::new();
            peer.read_to_end(&mut bytes)
                .await
                .expect("read closed peer");
            assert!(bytes.is_empty(), "automatic path must write no request");
        }
    });
}

#[test]
fn client_reload_safety_explicit_reload_still_writes_forced_reload() {
    let mut app = create_test_app();
    app.auto_server_reload = remote_auto_server_reload(true, true, true, true);
    app.is_remote = true;
    app.remote_server_has_update = Some(true);
    // Deterministically suppress client exec detection and its on-disk save.
    app.client_binary_mtime = None;
    app.input = "/reload".to_string();
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(async {
        let mut remote = RemoteConnection::dummy();
        remote.mark_history_loaded();
        let mut peer = remote.take_dummy_peer().expect("isolated socketpair peer");
        super::super::handle_remote_key(
            &mut app,
            KeyCode::Enter,
            KeyModifiers::empty(),
            &mut remote,
        )
        .await
        .expect("explicit reload");
        drop(remote);
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes)
            .await
            .expect("read closed peer");
        let wire = String::from_utf8(bytes).expect("JSON request");
        let requests: Vec<Request> = wire
            .lines()
            .map(|line| serde_json::from_str(line).expect("request"))
            .collect();
        assert_eq!(requests.len(), 1);
        assert!(matches!(requests[0], Request::Reload { force: true, .. }));
    });
    assert!(
        !app.auto_server_reload,
        "manual reload must not re-enable automatic policy"
    );
    assert!(
        !app.should_quit,
        "manual server reload must not exec the test client"
    );
}

#[test]
fn pending_server_reload_has_priority_over_rewind_history_wait() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for peer in [false, true] {
        let mut app = create_test_app();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.pending_server_reload = true;
        app.auto_server_reload = true;
        app.input = "unsent draft while restoring".into();
        app.cursor_pos = app.input.len();
        let draft = app.input_draft_snapshot();
        if peer {
            app.rewind_ui.replaced_session = Some("rewound-session".into());
        } else {
            app.rewind_ui.restore_request = Some((
                77,
                "rewound-session".into(),
                crate::protocol::RewindMode::ConversationOnly,
            ));
        }
        rt.block_on(process_remote_followups(&mut app, &mut remote));
        assert!(
            !app.pending_server_reload,
            "reload must run before rewind history waiting, peer={peer}"
        );
        assert_eq!(
            app.display_messages().last().unwrap().title.as_deref(),
            Some("Reload")
        );
        assert_eq!(app.input_draft_snapshot(), draft);
        assert!(!app.is_processing);
        assert!(app.current_message_id.is_none());
        assert!(
            app.rewind_ui.restore_request.is_some() || app.rewind_ui.replaced_session.is_some(),
            "reload must not discard the history gate"
        );
        if peer {
            app.input = "/server-reload".into();
            app.cursor_pos = app.input.len();
            let command = crate::tui::app::input::take_prepared_input(&mut app);
            rt.block_on(
                super::super::key_handling::submit_prepared_remote_enter_input(
                    &mut app,
                    &mut remote,
                    command,
                ),
            )
            .unwrap();
            assert!(
                app.input.is_empty(),
                "manual server reload must remain available while peer history is pending"
            );
            assert!(!app.is_processing);
            assert!(app.rewind_ui.replaced_session.is_some());
        }
    }
}

#[test]
fn manual_account_switch_disconnect_releases_pending_cycle_target_and_keeps_draft() {
    let mut app = create_test_app();
    app.remote_provider_oauth_account_label = Some("confirmed".into());
    app.pending_account_switch_target = Some(crate::tui::AccountPickerAction::Switch {
        provider_id: "openai".into(),
        label: "unconfirmed".into(),
    });
    app.input = "keep active draft".into();
    app.cursor_pos = app.input.len();
    let draft = app.input_draft_snapshot();
    let mut state = crate::tui::app::remote::RemoteRunState::default();
    crate::tui::app::remote::handle_disconnect(&mut app, &mut state, None);
    assert!(app.pending_account_switch_target.is_none());
    assert_eq!(
        app.remote_provider_oauth_account_label.as_deref(),
        Some("confirmed")
    );
    assert_eq!(app.input_draft_snapshot(), draft);
    assert!(app.pending_prompt_after_model_switch.is_none());
}
