// Purpose: Prove a prompt, a Stop and a closed session each end a parked provider wait for good, restored or not.
// Invariants: Requests cross the real client loop over a socket, and every case ends with reconnects in this daemon and the next.
use super::*;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const CONTINUE: &str = "Continue where you left off.";

struct Client {
    reader: BufReader<crate::transport::ReadHalf>,
    writer: WriteHalf,
    served: tokio::task::JoinHandle<Result<()>>,
}

impl Client {
    /// Connect as an editor's ACP bridge does for `session/load`, which says
    /// that it routes no approvals between prompts. `requests` follow right
    /// behind, before the daemon has answered the subscribe.
    async fn connect(server: &Server, id: &str, requests: &[serde_json::Value]) -> Self {
        let mut lines = json!({"type":"subscribe","id":1,"target_session_id":id,
            "client_instance_id":"acp","supports_turn_identity":true})
        .to_string();
        let route = json!({"type":"set_tool_approval","id":90,"enabled":false,
            "checks_access":true});
        for request in std::iter::once(&route).chain(requests) {
            lines.push_str(&format!("\n{request}"));
        }
        Self::open(server, &lines).await
    }

    /// Connect and send `lines`.
    async fn open(server: &Server, lines: &str) -> Self {
        let (stream, client) = crate::transport::stream_pair().unwrap();
        let served = tokio::spawn(crate::server::client_lifecycle::handle_client(
            stream,
            server.sessions.clone(),
            server.event_tx.clone(),
            server.provider.clone(),
            server.is_processing.clone(),
            server.session_id.clone(),
            server.client_count.clone(),
            server.client_connections.clone(),
            server.swarm_state.members.clone(),
            server.swarm_state.swarms_by_id.clone(),
            server.shared_context.clone(),
            server.swarm_state.plans.clone(),
            server.swarm_state.coordinators.clone(),
            server.file_touch.clone(),
            server.channel_subscriptions.clone(),
            server.channel_subscriptions_by_session.clone(),
            server.client_debug_state.clone(),
            server.client_debug_response_tx.clone(),
            server.event_history.clone(),
            server.event_counter.clone(),
            server.swarm_event_tx.clone(),
            "test-server".into(),
            "🌿".into(),
            Arc::new(crate::mcp::SharedMcpPool::from_default_config()),
            server.shutdown_signals.clone(),
            server.soft_interrupt_queues.clone(),
            server.await_members_runtime.clone(),
            server.swarm_mutation_runtime.clone(),
        ));
        let (reader, writer) = client.into_split();
        let mut client = Self {
            reader: BufReader::new(reader),
            writer,
            served,
        };
        client.send(lines).await;
        client
    }

    async fn send(&mut self, line: &str) {
        self.writer
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
    }

    /// Read until `wanted`, looking inside turn events.
    async fn until(&mut self, wanted: impl Fn(&ServerEvent) -> bool) {
        let seen = async {
            loop {
                let mut line = String::new();
                assert!(self.reader.read_line(&mut line).await.unwrap() > 0);
                let event = match serde_json::from_str(&line).unwrap() {
                    ServerEvent::TurnEvent { event, .. } => *event,
                    event => event,
                };
                if wanted(&event) {
                    return;
                }
            }
        };
        tokio::time::timeout(DAY, seen).await.expect("daemon event");
    }

    async fn disconnect(self) {
        drop((self.reader, self.writer));
        self.served.await.unwrap().unwrap();
        pass(Duration::from_secs(2)).await;
    }
}

fn parked(event: &ServerEvent) -> bool {
    matches!(
        event,
        ServerEvent::Error {
            server_resumes: true,
            ..
        }
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Wait {
    /// Parked by this daemon while the client is attached.
    Live,
    /// Restored by this client's attach after a daemon restart.
    Restored,
    /// The request follows the attach at once, racing the restore.
    Restoring,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Prompt,
    Stop,
    /// `session/close`: a Cancel, then the bridge drops the connection.
    Close,
}

/// A stored session whose last turn is over.
fn idle_session() -> String {
    let mut session = Session::create(None, None);
    for (role, text) in [
        (Role::User, "start the build"),
        (Role::Assistant, "started"),
    ] {
        session.add_message(
            role,
            vec![ContentBlock::Text {
                text: text.into(),
                cache_control: None,
            }],
        );
    }
    session.save().unwrap();
    session.id
}

fn run(wait: Wait, action: Action) {
    let case = format!("{wait:?} {action:?}");
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let id = if wait == Wait::Live {
        idle_session()
    } else {
        park_wake(&provider).0
    };
    let request = match action {
        Action::Prompt => json!({"type":"message","id":2,"content":CONTINUE}),
        Action::Stop | Action::Close => json!({"type":"cancel","id":2}),
    };
    let expected = if action == Action::Prompt { 2 } else { 1 };

    let (session, calls, label) = (id.clone(), provider.clone(), case.clone());
    daemon(&provider, move |server| async move {
        let early = std::slice::from_ref(&request);
        // The bridge can only close a session whose attach was answered.
        let pipelined = wait == Wait::Restoring && action != Action::Close;
        let early = if pipelined { early } else { &[] };
        let mut client = Client::connect(&server, &session, early).await;
        if wait == Wait::Restoring && action == Action::Close {
            client
                .until(|event| matches!(event, ServerEvent::Done { id: 1 }))
                .await;
            client.send(&request.to_string()).await;
        } else if wait != Wait::Restoring {
            if wait == Wait::Live {
                client
                    .until(|event| matches!(event, ServerEvent::Done { id: 1 }))
                    .await;
                let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
                let swarm = context(&server);
                assert!(
                    run_live_turn_if_idle(&session, &wake, None, &server.sessions, swarm).await
                );
            }
            client.until(parked).await;
            assert!(usage_limit_resume::has_pending_resume(&session), "{label}");
            client.send(&request.to_string()).await;
        }
        match action {
            Action::Prompt => {
                client
                    .until(|event| matches!(event, ServerEvent::Done { id: 2 }))
                    .await
            }
            Action::Stop => {
                client
                    .until(|event| matches!(event, ServerEvent::Interrupted))
                    .await
            }
            Action::Close => {}
        }
        if action != Action::Close {
            // The client stays attached past the reset the wait was parked on.
            pass(3 * DAY).await;
            assert_eq!(calls.calls(), expected, "{label}: still attached");
        }
        client.disconnect().await;
        assert!(!usage_limit_resume::has_pending_resume(&session), "{label}");
        let again = Client::connect(&server, &session, &[]).await;
        pass(3 * DAY).await;
        assert_eq!(calls.calls(), expected, "{label}: reconnected");
        // This daemon dies with the client attached.
        drop(again);
    });
    assert!(usage_limit_resume::pending_state(&id).unwrap().is_none());

    let (calls, label) = (provider.clone(), case.clone());
    daemon(&provider, move |server| async move {
        let _client = Client::connect(&server, &id, &[]).await;
        pass(3 * DAY).await;
        assert_eq!(calls.calls(), expected, "{label}: next daemon");
    });
    if action == Action::Prompt {
        let requests = provider.requests.lock().unwrap();
        let prompts = user_texts(&requests[1]);
        let sent = prompts.iter().filter(|text| text.contains(CONTINUE));
        assert_eq!(sent.count(), 1, "{case}: {prompts:?}");
    }
}

#[test]
fn prompt_continues_a_parked_turn_once() {
    for wait in [Wait::Live, Wait::Restored, Wait::Restoring] {
        run(wait, Action::Prompt);
    }
}

#[test]
fn stop_ends_a_parked_wait_for_good() {
    for wait in [Wait::Live, Wait::Restored, Wait::Restoring] {
        run(wait, Action::Stop);
    }
}

#[test]
fn closing_the_session_ends_a_parked_wait_for_good() {
    for wait in [Wait::Live, Wait::Restored, Wait::Restoring] {
        run(wait, Action::Close);
    }
}

/// `/clear` in the only window ends the wait, and leaves no record behind.
#[test]
fn clearing_the_session_ends_a_parked_wait() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let (id, _) = park_wake(&provider);
    let (session, calls) = (id.clone(), provider.clone());
    daemon(&provider, move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(parked).await;
        client
            .send(&json!({"type":"clear","id":2}).to_string())
            .await;
        client
            .until(|event| match event {
                ServerEvent::Error { id: 2, message, .. } => panic!("clear refused: {message}"),
                event => matches!(event, ServerEvent::Done { id: 2 }),
            })
            .await;
        pass(DAY).await;
        assert_eq!(calls.calls(), 1);
    });
    assert!(usage_limit_resume::pending_state(&id).unwrap().is_none());
}

/// The disk takes neither the stop nor the removal of the record, so a restart
/// would send the turn again. The person is told, and can stop it again.
#[cfg(unix)]
#[test]
fn a_stop_the_disk_refuses_is_told_and_works_when_repeated() {
    use std::os::unix::fs::PermissionsExt;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let (id, _) = park_wake(&provider);
    let waits = crate::storage::jcode_dir().unwrap().join("provider-waits");
    let folder = move |mode| {
        std::fs::set_permissions(&waits, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let (session, calls) = (id.clone(), provider.clone());
    let told = daemon(&provider, move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(parked).await;
        let mut told = Vec::new();
        for mode in [0o500, 0o700] {
            folder(mode);
            client.send(r#"{"type":"cancel","id":2}"#).await;
            let failed = std::cell::Cell::new(false);
            client
                .until(|event| {
                    if let ServerEvent::Error { id: 2, message, .. } = event {
                        failed.set(message.contains("Retry Stop"));
                        return true;
                    }
                    matches!(event, ServerEvent::Interrupted)
                })
                .await;
            told.push(failed.get());
        }
        pass(3 * DAY).await;
        assert_eq!(calls.calls(), 1, "still attached");
        told
    });
    assert_eq!(told, [true, false], "told of a failed stop");
    assert!(usage_limit_resume::pending_state(&id).unwrap().is_none());
    let calls = provider.clone();
    daemon(&provider, move |server| async move {
        let _client = Client::connect(&server, &id, &[]).await;
        pass(3 * DAY).await;
        assert_eq!(calls.calls(), 1, "next daemon");
    });
}

#[cfg(unix)]
#[test]
fn closing_an_unloaded_session_fails_while_the_disk_keeps_its_wait() {
    use std::os::unix::fs::PermissionsExt;
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let (id, _) = park_wake(&provider);
    let waits = crate::storage::jcode_dir().unwrap().join("provider-waits");
    let session = id.clone();
    daemon(&provider, move |server| async move {
        let close = json!({"type":"cancel","id":9,"close":session}).to_string();
        for (mode, closes) in [(0o500, false), (0o700, true)] {
            std::fs::set_permissions(&waits, std::fs::Permissions::from_mode(mode)).unwrap();
            let answer = |event: &ServerEvent| match event {
                ServerEvent::Error { id: 9, .. } => !closes,
                ServerEvent::SessionRetired { id: 9 } => closes,
                _ => false,
            };
            Client::open(&server, &close).await.until(answer).await;
        }
    });
    assert!(usage_limit_resume::pending_state(&id).unwrap().is_none());
}

/// The narrowest race: the restore has read the record, and owns nothing yet.
#[test]
fn cancel_beats_a_restore_that_already_read_the_record() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let (id, _) = park_wake(&provider);
    let calls = provider.clone();
    daemon(&provider, move |server| async move {
        let registry = Registry::new(server.provider.clone()).await;
        let agent = Arc::new(Mutex::new(Agent::new_with_session(
            server.provider.clone(),
            registry,
            Session::load(&id).unwrap(),
            None,
        )));
        let (event_tx, _events) = mpsc::unbounded_channel();
        let mut members = server.swarm_state.members.write().await;
        members.insert(id.clone(), member(&id, event_tx));
        let (session, held, swarm) = (id.clone(), agent.clone(), context(&server));
        let restore = tokio::spawn(async move {
            usage_limit_resume::restore_parked_wait_on_attach(&session, &held, swarm).await
        });
        while agent.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
        // It holds the agent, and waits for the member list behind this guard.
        swarm::cancel_session_turn(&id).await.unwrap();
        drop(members);
        assert!(restore.await.unwrap(), "the restore went ahead");
        pass(3 * DAY).await;
        assert_eq!(calls.calls(), 1);
        assert!(!usage_limit_resume::has_pending_resume(&id));
        assert!(agent.lock().await.claim_server_turn().is_ok());
    });
}

#[path = "parked_wait_replay.rs"]
mod replay;
#[path = "parked_wait_unattended.rs"]
mod unattended;
