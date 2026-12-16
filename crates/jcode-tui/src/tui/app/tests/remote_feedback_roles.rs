// Purpose: Check that remote feedback roles reach the Split wire without client model overrides.
// Invariants: Review and judge roles leave model choice to the host. Ordinary splits retain their wire format.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_feedback_roles.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use crate::protocol::Request;
use tokio::io::{AsyncBufReadExt, BufReader};

const ROLES: [(&str, &str); 4] = [
    ("/review", "review"),
    ("/autoreview now", "autoreview"),
    ("/judge", "judge"),
    ("/autojudge now", "autojudge"),
];

async fn split_request(
    reader: &mut BufReader<crate::transport::ReadHalf>,
) -> (u64, Option<String>, String) {
    loop {
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line))
            .await
            .expect("split request timeout")
            .unwrap();
        match serde_json::from_str::<Request>(&line).unwrap() {
            Request::Split { id, feedback_role } => return (id, feedback_role, line),
            Request::ConfigureTools { .. } => {}
            other => panic!("unexpected feedback request: {other:?}"),
        }
    }
}

fn feedback_app() -> App {
    let mut app = create_test_app();
    app.is_remote = true;
    app.onboarding_startup_checked = true;
    app.session
        .set_agent_model_override("review", Some("laptop-review-choice".into()))
        .unwrap();
    app.session
        .set_agent_model_override("judge", Some("laptop-judge-choice".into()))
        .unwrap();
    app.session.save().unwrap();
    app.remote_session_id = Some(app.session.id.clone());
    app
}

#[test]
fn remote_feedback_roles_reach_immediate_and_queued_split_requests() {
    with_temp_jcode_home(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for (command, role) in ROLES {
            for queued in [false, true] {
                let mut app = feedback_app();
                app.is_processing = queued;
                app.current_message_id = queued.then_some(400);
                runtime.block_on(async {
                    let mut remote = crate::tui::backend::RemoteConnection::dummy();
                    remote.set_session_id(app.session.id.clone());
                    remote.mark_history_loaded();
                    let (reader, _writer) = remote.take_dummy_peer().unwrap().into_split();
                    let mut reader = BufReader::new(reader);
                    app.input = command.into();
                    app.cursor_pos = app.input.len();
                    app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote)
                        .await
                        .unwrap();
                    assert_eq!(app.pending_split_request, queued);
                    if queued {
                        app.is_processing = false;
                        app.current_message_id = None;
                        super::super::remote::process_remote_followups(&mut app, &mut remote).await;
                    }
                    let (_, actual, _) = split_request(&mut reader).await;
                    assert_eq!(actual.as_deref(), Some(role), "{command} queued={queued}");
                    assert!(
                        app.pending_split_model_override.is_none(),
                        "{command} queued={queued}"
                    );
                    assert!(app.pending_split_provider_key_override.is_none());
                });
            }
        }
    });
}

#[test]
fn remote_feedback_roles_keep_server_model_and_route_after_split_response() {
    with_temp_jcode_home(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for (command, role) in ROLES {
            let mut app = feedback_app();
            runtime.block_on(async {
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                remote.set_session_id(app.session.id.clone());
                remote.mark_history_loaded();
                let (reader, _writer) = remote.take_dummy_peer().unwrap().into_split();
                let mut reader = BufReader::new(reader);
                app.input = command.into();
                app.cursor_pos = app.input.len();
                app.handle_remote_key(KeyCode::Enter, KeyModifiers::NONE, &mut remote)
                    .await
                    .unwrap();
                let (id, _, _) = split_request(&mut reader).await;
                let mut child = crate::session::Session::create(Some(app.session.id.clone()), None);
                child.model = Some("server-future-feedback-model".into());
                child.provider_key = Some("server-provider-account".into());
                child.route_api_method = Some("server-api-route".into());
                child.save().unwrap();
                app.handle_server_event(
                    crate::protocol::ServerEvent::SplitResponse {
                        id,
                        new_session_id: child.id.clone(),
                        new_session_name: "feedback child".into(),
                    },
                    &mut remote,
                );
                let saved = crate::session::Session::load(&child.id).unwrap();
                assert_eq!(saved.model, child.model, "{role}");
                assert_eq!(saved.provider_key, child.provider_key, "{role}");
                assert_eq!(saved.route_api_method, child.route_api_method, "{role}");
                assert_eq!(saved.title.as_deref(), Some(role));
                assert_eq!(saved.parent_id.as_deref(), Some(app.session.id.as_str()));
                assert!(!app.pending_split_request);
                assert!(app.pending_split_startup_message.is_none());
                let startup = App::restore_input_for_reload(&child.id).unwrap();
                assert_eq!(startup.hidden_queued_system_messages.len(), 1);
                assert!(startup.hidden_queued_system_messages[0].contains(app.session.id.as_str()));
            });
        }
    });
}

#[test]
fn remote_feedback_roles_leave_ordinary_and_prompt_splits_on_legacy_wire() {
    with_temp_jcode_home(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for queued_prompt in [false, true] {
            let mut app = feedback_app();
            runtime.block_on(async {
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                remote.set_session_id(app.session.id.clone());
                remote.mark_history_loaded();
                let (reader, _writer) = remote.take_dummy_peer().unwrap().into_split();
                let mut reader = BufReader::new(reader);
                if queued_prompt {
                    app.pending_split_label = Some("Prompt".into());
                    app.pending_split_request = true;
                    super::super::remote::process_remote_followups(&mut app, &mut remote).await;
                } else {
                    remote.split().await.unwrap();
                }
                let (_, role, raw) = split_request(&mut reader).await;
                assert!(role.is_none(), "{raw}");
                assert!(!raw.contains("feedback_role"), "{raw}");
            });
        }
    });
}
