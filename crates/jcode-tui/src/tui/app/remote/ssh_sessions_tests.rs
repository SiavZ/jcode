// Purpose: Inspect remote navigation, fork and control requests using a dummy transport.
// Invariants: Match exact command tokens and verify prompt delivery after host-side navigation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/ssh_sessions_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;
use crate::protocol::Request;
use tokio::io::{AsyncBufReadExt, BufReader};

async fn read_request(reader: &mut BufReader<crate::transport::ReadHalf>) -> Request {
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line))
        .await
        .expect("remote control request timeout")
        .unwrap();
    serde_json::from_str(&line).unwrap()
}

fn history(session_id: &str) -> ServerEvent {
    serde_json::from_value(serde_json::json!({"type": "history", "id": 42,
        "session_id": session_id, "messages": [], "mcp_servers": [], "skills": []}))
    .unwrap()
}

#[test]
fn ssh_session_tokens_do_not_claim_skills_or_paths() {
    for command in [
        "/resume",
        "/sessions",
        "/session",
        "/active",
        "/catchup",
        "/back",
        "/save",
        "/unsave",
        "/fork",
        "/split",
        "/btw",
        "/transfer",
        "/transcript",
    ] {
        assert_eq!(token(command), Some((command, "")));
    }
    assert_eq!(
        token(" /btw  why does this work? "),
        Some(("/btw", "why does this work?"))
    );
    for input in [
        "/resume-helper",
        "/sessions/new",
        "/home/me/session",
        "/saved",
        "ordinary text",
    ] {
        assert!(token(input).is_none(), "{input}");
    }
}

#[test]
fn ssh_fork_hotkey_forks_on_the_host_and_stages_the_prompt() {
    if crate::tui::app::commands_dispatch::ssh_test_runs_in_child(
        "ssh_fork_hotkey_forks_on_the_host_and_stages_the_prompt",
    ) {
        return;
    }
    use crossterm::event::{KeyCode, KeyModifiers};
    crate::env::set_var("JCODE_SSH_BINARY", "/opt/jcode");
    crate::env::set_var("JCODE_SSH_WORKING_DIR", "/srv/repo");
    crate::env::remove_var("JCODE_SSH_SERVER_SOCKET");
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut remote = RemoteConnection::dummy();
        remote.set_session_id("remote-parent".into());
        remote.mark_history_loaded();
        let peer = remote.take_dummy_peer().unwrap();
        let (reader, _writer) = peer.into_split();
        let mut reader = BufReader::new(reader);

        app.handle_remote_key(KeyCode::Char(' '), KeyModifiers::SUPER, &mut remote)
            .await
            .unwrap();
        assert!(app.route_next_prompt_to_new_session, "hotkey must arm over SSH");
        app.input = "work on this in a fork".into();
        app.cursor_pos = app.input.len();
        app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote)
            .await
            .unwrap();
        let id = match read_request(&mut reader).await {
            Request::Split { id, .. } => id,
            other => panic!("{other:?}"),
        };
        assert!(app.input.is_empty());

        let response = ServerEvent::SplitResponse {
            id,
            new_session_id: "remote-fork".into(),
            new_session_name: "fork".into(),
        };
        assert!(!handle_event(&mut app, &mut remote, &response).await.unwrap());
        handle_server_event(&mut app, response, &mut remote);
        assert!(app.pending_split_prompt.is_none());
        assert!(!app.is_processing, "the parent stays idle");
        assert_eq!(remote.session_id(), Some("remote-parent"), "parent stays attached");
        let staged = App::restore_input_for_reload("remote-fork").expect("prompt staged for child");
        assert_eq!(staged.input, "work on this in a fork");
        assert!(staged.submit_on_restore);
        let shown = &app.display_messages.last().unwrap().content;
        assert!(!shown.contains("unavailable in SSH mode"), "{shown}");
        assert!(
            shown.contains("jcode --ssh test-remote --ssh-binary /opt/jcode --remote-working-dir /srv/repo --resume remote-fork"),
            "{shown}"
        );
    });
}

#[test]
fn ssh_session_wire_controls_and_navigation() {
    if crate::tui::app::commands_dispatch::ssh_test_runs_in_child(
        "ssh_session_wire_controls_and_navigation",
    ) {
        return;
    }
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut remote = RemoteConnection::dummy();
        remote.set_session_id("remote-parent".into());
        remote.mark_history_loaded();
        app.set_remote_prompt_history_session("remote-parent");
        let peer = remote.take_dummy_peer().unwrap();
        let (reader, _writer) = peer.into_split();
        let mut reader = BufReader::new(reader);

        for (input, command) in [("/resume", "sessions"), ("/sessions saved", "sessions"),
            ("/session", "session"), ("/active", "active"), ("/catchup", "catchup"),
            ("/transcript", "transcript"), ("/transcript path", "transcript")] {
            assert!(handle_command(&mut app, &mut remote, input).await.unwrap());
            assert!(matches!(read_request(&mut reader).await,
                Request::RuntimeCommand { command: actual, .. } if actual == command));
        }
        handle_command(&mut app, &mut remote, "/save useful remote work").await.unwrap();
        assert!(matches!(read_request(&mut reader).await,
            Request::SetSessionSaved { saved: true, label: Some(label), .. } if label == "useful remote work"));
        handle_command(&mut app, &mut remote, "/unsave").await.unwrap();
        assert!(matches!(read_request(&mut reader).await, Request::SetSessionSaved { saved: false, .. }));

        handle_command(&mut app, &mut remote, "/resume remote-only-child").await.unwrap();
        assert!(matches!(read_request(&mut reader).await,
            Request::ResumeSession { session_id, client_has_local_history: false, allow_session_takeover: false, .. }
            if session_id == "remote-only-child"));
        assert!(!remote.has_loaded_history());
        assert!(app.ssh_sessions.back.is_empty(), "do not commit navigation before success");
        let mut stale = history("remote-only-child");
        if let ServerEvent::History { id, .. } = &mut stale { *id = 0; }
        assert!(!handle_event(&mut app, &mut remote, &stale).await.unwrap());
        handle_server_event(&mut app, stale, &mut remote);
        assert!(app.ssh_sessions.navigation.is_some(), "stale history cannot confirm attachment");
        assert!(app.ssh_sessions.back.is_empty());
        let target_history = history("remote-only-child");
        assert!(!handle_event(&mut app, &mut remote, &target_history).await.unwrap());
        handle_server_event(&mut app, target_history, &mut remote);
        assert_eq!(app.ssh_sessions.back, ["remote-parent"]);

        handle_command(&mut app, &mut remote, "/back").await.unwrap();
        let back_id = match read_request(&mut reader).await {
            Request::ResumeSession { id, session_id, .. } => { assert_eq!(session_id, "remote-parent"); id },
            other => panic!("unexpected {other:?}"),
        };
        let rejected = ServerEvent::Error { server_resumes: false, id: back_id,
            message: "still attached elsewhere".into(), retry_after_secs: None };
        handle_event(&mut app, &mut remote, &rejected).await.unwrap();
        handle_server_event(&mut app, rejected, &mut remote);
        assert_eq!(app.ssh_sessions.back, ["remote-parent"], "failed back must be retryable");
        assert!(matches!(read_request(&mut reader).await, Request::GetHistory { .. }));
        assert!(app.ssh_sessions.navigation.is_none());

        handle_command(&mut app, &mut remote, "/back").await.unwrap();
        assert!(matches!(read_request(&mut reader).await, Request::ResumeSession { .. }));
        let target_history = history("remote-parent");
        handle_event(&mut app, &mut remote, &target_history).await.unwrap();
        handle_server_event(&mut app, target_history, &mut remote);
        remote.set_session_id("remote-parent".into());
        assert!(app.ssh_sessions.back.is_empty());

        handle_command(&mut app, &mut remote, "/btw a remote side question").await.unwrap();
        let split_id = match read_request(&mut reader).await { Request::Split { id, .. } => id, other => panic!("{other:?}") };
        let response = ServerEvent::SplitResponse { id: split_id, new_session_id: "remote-fork".into(), new_session_name: "fork".into() };
        assert!(handle_event(&mut app, &mut remote, &response).await.unwrap());
        assert!(matches!(read_request(&mut reader).await, Request::ResumeSession { session_id, .. } if session_id == "remote-fork"));
        assert!(app.ssh_sessions.ready_prompt.is_none(), "never send side question before child attachment");
        let mut stale_child = history("remote-fork");
        if let ServerEvent::History { id, .. } = &mut stale_child { *id = 0; }
        handle_event(&mut app, &mut remote, &stale_child).await.unwrap();
        handle_server_event(&mut app, stale_child, &mut remote);
        assert!(app.ssh_sessions.ready_prompt.is_none(), "stale history cannot release a side question");
        assert!(app.ssh_sessions.navigation.is_some());
        let target_history = history("remote-fork");
        handle_event(&mut app, &mut remote, &target_history).await.unwrap();
        handle_server_event(&mut app, target_history, &mut remote);
        assert_eq!(app.ssh_sessions.ready_prompt.as_deref(), Some("a remote side question"));
        assert_eq!(app.ssh_sessions.back, ["remote-parent"]);
        assert!(app.pending_split_startup_message.is_none(), "must not stage a local terminal child launch");
        app.ssh_sessions.ready_prompt = None;
        remote.set_session_id("remote-fork".into());

        handle_command(&mut app, &mut remote, "/transfer").await.unwrap();
        let transfer_id = match read_request(&mut reader).await { Request::Transfer { id } => id, other => panic!("{other:?}") };
        handle_event(&mut app, &mut remote, &ServerEvent::Error {
server_resumes: false, id: transfer_id,
            message: "compaction failed".into(), retry_after_secs: None }).await.unwrap();
        assert!(app.ssh_sessions.child.is_none());
        handle_command(&mut app, &mut remote, "/catchup current").await.unwrap();
        assert!(matches!(read_request(&mut reader).await, Request::GetHistory { .. }));
        assert!(!remote.has_loaded_history());
    });
}
