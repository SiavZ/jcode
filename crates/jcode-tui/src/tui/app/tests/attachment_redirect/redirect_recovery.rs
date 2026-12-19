// Purpose: Recover interrupted image follow-ups and check dialog focus after disconnect.
// Invariants: Busy rejection preserves image-only input. Recovery leaves unrelated composer content intact.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// ├── crates/jcode-message-types/src/ask_user.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_disconnect_recovers_inflight_image_with_queued_text() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "inflight image prompt".to_string(),
        images: vec![("image/png".to_string(), "aGk=".to_string())],
        is_system: true,
        system_reminder: None,
        auto_retry: false,
        retry_attempts: 0,
        retry_at: None,
        overload_attempts: 0,
    });
    let mut state = remote::RemoteRunState::default();
    remote::handle_disconnect(&mut app, &mut state, None);
    assert_eq!(
        (app.queued_messages, app.queued_message_images),
        (
            vec!["inflight image prompt".to_string()],
            vec![("image/png".to_string(), "aGk=".to_string())]
        )
    );
}

#[test]
fn test_busy_rejection_recovers_image_only_followup() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: String::new(),
        images: vec![("image/png".to_string(), "aGk=".to_string())],
        is_system: false,
        system_reminder: None,
        auto_retry: false,
        retry_attempts: 0,
        retry_at: None,
        overload_attempts: 0,
    });

    app.is_remote = true;
    app.auto_poke_incomplete_todos = false;
    remote.mark_history_loaded();
    rt.block_on(remote::begin_remote_send(
        &mut app,
        &mut remote,
        String::new(),
        vec![("image/png".to_string(), "aGk=".to_string())],
        false,
        None,
        false,
        0,
    ))
    .unwrap();
    let rejected_id = app.current_message_id.unwrap();
    app.queued_messages.clear();
    app.queued_message_images.clear();
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: rejected_id,
            message: "Already processing a message".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    assert!(app.rate_limit_pending_message.is_none());
    assert_eq!(app.queued_messages, vec![String::new()]);
    assert_eq!(
        app.queued_message_images,
        vec![("image/png".to_string(), "aGk=".to_string())]
    );

    app.is_processing = false;
    app.pending_queued_dispatch = false;
    rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
    let pending = app.rate_limit_pending_message.as_ref().unwrap();
    assert!(pending.content.is_empty());
    assert_eq!(
        pending.images,
        vec![("image/png".to_string(), "aGk=".to_string())]
    );
}

#[test]
fn test_disconnect_recovers_interleave_image_without_touching_composer() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    app.interleave_message = Some("describe this image".to_string());
    app.interleave_images = vec![("image/png".to_string(), "aGk=".to_string())];
    let mut state = remote::RemoteRunState::default();
    remote::handle_disconnect(&mut app, &mut state, None);
    assert_eq!(
        (
            app.queued_messages,
            app.queued_message_images,
            app.pending_images
        ),
        (
            vec!["describe this image".to_string()],
            vec![("image/png".to_string(), "aGk=".to_string())],
            vec![]
        )
    );
}

#[test]
fn test_disconnect_closes_ask_user_dialog_and_paste_targets_it() {
    use crate::protocol::{AskUserOption, AskUserQuestion};
    let mut app = create_test_app();
    let question = AskUserQuestion {
        question: "Which?".into(),
        header: "Pick".into(),
        options: ["a", "b"]
            .map(|label| AskUserOption {
                label: label.into(),
                description: String::new(),
            })
            .to_vec(),
        multi_select: false,
    };
    app.open_ask_user_dialog("ask-1".into(), vec![question]);
    let composer = app.input.clone();
    app.handle_paste("pasted".into());
    assert_eq!(app.input, composer, "paste must not reach the composer");
    let mut state = remote::RemoteRunState::default();
    remote::handle_disconnect(&mut app, &mut state, None);
    assert!(app.dialog.is_none(), "a dead connection's questions close");
}
