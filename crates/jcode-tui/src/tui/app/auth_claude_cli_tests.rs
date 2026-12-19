// Purpose: Exercise supersession, reconnect and daemon capture ordering without opening a terminal.
// Invariants: Cancel only the original receipt and ignore unrelated capture replies.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
//! Purpose: Regress CLI cancellation, late completion, and reconnect correlation without launching a terminal.
use super::*;
use crate::protocol::ServerEvent;
use tokio::io::AsyncBufReadExt;

fn flow(app: &App) -> Arc<LoginFlow> {
    match &app.pending_login {
        Some(PendingLogin::ClaudeCli { flow, .. }) => flow.clone(),
        _ => panic!("expected a pending CLI receipt"),
    }
}
#[test]
fn cancel_and_supersede_retire_only_their_own_receipt() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut app = crate::tui::app::tests::create_test_app();
    app.start_claude_code_cli_login();
    let first = flow(&app);
    app.start_claude_code_cli_login();
    let second = flow(&app);
    assert_ne!(first.attempt, second.attempt);
    assert!(!first.path.exists());
    assert!(first.result().is_err());
    let before = app.display_messages().len();
    app.handle_login_completed(LoginCompleted {
        provider: format!("claude_cli#{}", first.attempt),
        success: true,
        message: "stale".into(),
    });
    assert_eq!(app.display_messages().len(), before);
    assert_eq!(flow(&app).attempt, second.attempt);
    let pending = app.pending_login.take().unwrap();
    app.handle_login_input(pending, "/cancel".into());
    assert!(app.pending_login.is_none());
    assert!(!second.path.exists());
    assert!(second.result().is_err());
    app.handle_login_completed(LoginCompleted {
        provider: format!("claude_cli#{}", second.attempt),
        success: true,
        message: "late".into(),
    });
    assert!(app.pending_login.is_none());
}
#[test]
fn daemon_capture_precedes_terminal_and_resume_keeps_the_attempt() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut app = crate::tui::app::tests::create_test_app();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
    app.is_remote = true;
    app.remote_session_id = Some("session-original".into());
    app.start_claude_code_cli_login();
    let pending = flow(&app);
    assert!(app.claude_cli_activation_pending());
    assert!(
        !app.display_messages()
            .iter()
            .any(|message| message.content.contains("--claude-code-completion"))
    );
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let peer = remote.take_dummy_peer().unwrap();
    let (reader, _writer) = peer.into_split();
    let mut reader = tokio::io::BufReader::new(reader);
    app.send_pending_claude_cli_controls(&mut remote)
        .await
        .unwrap();
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        reader.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    let crate::protocol::Request::RuntimeCommand { id, args, .. } =
        serde_json::from_str(&line).unwrap()
    else {
        panic!("expected capture");
    };
    assert_eq!(args[0], "cli-capture");
    let captured: crate::auth::account_selectors::StartupAccountRequest =
        serde_json::from_str(&args[1]).unwrap();
    assert_eq!(captured.attempt, pending.attempt);
    assert_eq!(
        captured.target_session_id.as_deref(),
        Some("session-original")
    );
    let ack = |id| ServerEvent::RuntimeCommandResult {
        id,
        command: "ssh_account".into(),
        message: String::new(),
        data: serde_json::json!({"startup_account":{"attempt":pending.attempt,"session_id":"session-original","applied":false}}),
    };
    assert!(app.handle_claude_cli_control_event(&ack(id)));
    let terminal_messages = app
        .display_messages()
        .iter()
        .filter(|message| message.content.contains("--claude-code-completion"))
        .count();
    assert_eq!(terminal_messages, 1);
    app.reconnect_claude_cli_login();
    app.send_pending_claude_cli_controls(&mut remote)
        .await
        .unwrap();
    line.clear();
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        reader.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    let crate::protocol::Request::RuntimeCommand { id, args, .. } =
        serde_json::from_str(&line).unwrap()
    else {
        panic!("expected resume");
    };
    assert_eq!(args[0], "cli-resume");
    assert_eq!(
        serde_json::from_str::<crate::auth::account_selectors::StartupAccountRequest>(&args[1])
            .unwrap(),
        captured
    );
    assert!(app.handle_claude_cli_control_event(&ack(id)));
    assert_eq!(
        app.display_messages()
            .iter()
            .filter(|message| message.content.contains("--claude-code-completion"))
            .count(),
        terminal_messages
    );
    });
}
#[test]
fn unrelated_capture_receipt_never_launches_the_cli() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut app = crate::tui::app::tests::create_test_app();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
    app.is_remote = true;
    app.remote_session_id = Some("session-original".into());
    app.start_claude_code_cli_login();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.send_pending_claude_cli_controls(&mut remote)
        .await
        .unwrap();
    let id = match &app.pending_login {
        Some(PendingLogin::ClaudeCli {
            activation: Activation::Capturing(id),
            ..
        }) => *id,
        _ => panic!("expected sent capture"),
    };
    assert!(app.handle_claude_cli_control_event(&ServerEvent::RuntimeCommandResult { id, command:"ssh_account".into(), message:String::new(), data:serde_json::json!({"startup_account":{"attempt":"unrelated","session_id":"session-original"}}) }));
    assert!(app.pending_login.is_none());
    assert!(
        !app.display_messages()
            .iter()
            .any(|message| message.content.contains("--claude-code-completion"))
    );
    });
}
