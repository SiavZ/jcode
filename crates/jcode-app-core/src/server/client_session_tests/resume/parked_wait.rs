// Purpose: Prove a Claude Code wake parked on a usage limit resumes once when a client reattaches after a daemon restart.
// Invariants: The real driver parks the wake and the real attach handler restores it; only the provider and the client socket are fakes.
#![allow(clippy::await_holding_lock)]
use super::*;
use crate::message::{Role, StreamEvent};
use crate::server::live_turn::{LiveTurnSwarmContext, run_live_turn_if_idle};
use crate::server::usage_limit_resume::{self, ResumeState};
use crate::server::{Server, swarm};
use crate::session::Session;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

const RESET: Duration = Duration::from_secs(7200);
const DAY: Duration = Duration::from_secs(24 * 3600);

/// Named like Claude Code; its first `limited` requests hit the usage limit.
#[derive(Clone)]
struct ClaudeProvider {
    limited: usize,
    requests: Arc<StdMutex<Vec<Vec<Message>>>>,
}

impl ClaudeProvider {
    fn new(limited: usize) -> Arc<Self> {
        Arc::new(Self {
            limited,
            requests: Arc::default(),
        })
    }

    fn calls(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

#[async_trait]
impl Provider for ClaudeProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let call = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(messages.to_vec());
            requests.len()
        };
        if call <= self.limited {
            let error = jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
                anyhow!("Usage limit reached for this account"),
                Some(RESET),
            );
            return Ok(Box::pin(tokio_stream::iter([Err(error)])));
        }
        Ok(Box::pin(tokio_stream::iter([
            Ok(StreamEvent::TextDelta("answered after the reset".into())),
            Ok(StreamEvent::MessageEnd { stop_reason: None }),
        ])))
    }

    fn name(&self) -> &str {
        "claude-code"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    fn is_stale_wake(&self, _: &str) -> bool {
        false
    }
}

fn context(server: &Server) -> LiveTurnSwarmContext {
    LiveTurnSwarmContext::new(
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        &server.event_history,
        &server.event_counter,
        &server.swarm_event_tx,
    )
}

fn member(id: &str, event_tx: mpsc::UnboundedSender<ServerEvent>) -> SwarmMember {
    SwarmMember {
        session_id: id.into(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: None,
        swarm_enabled: false,
        status: "ready".into(),
        detail: None,
        task_label: None,
        friendly_name: None,
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".into(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: false,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: Default::default(),
    }
}

/// Run `body` as one daemon. Dropping its runtime kills every task without
/// cleanup, as a daemon death does.
fn daemon<T: Send + 'static, F: std::future::Future<Output = T>>(
    provider: &Arc<ClaudeProvider>,
    body: impl FnOnce(Server) -> F + Send + 'static,
) -> T {
    let provider = provider.clone();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async move { body(Server::new(provider)).await })
    })
    .join()
    .expect("daemon fixture panicked")
}

/// A daemon that parks a Claude Code wake of an attached session, then dies.
fn park_wake(provider: &Arc<ClaudeProvider>) -> (String, ResumeState) {
    let id = daemon(provider, |server| async move {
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
        let id = session.id.clone();
        let registry = Registry::new(server.provider.clone()).await;
        let agent = Agent::new_with_session(server.provider.clone(), registry, session, None);
        server
            .sessions
            .write_for_test()
            .await
            .insert(id.clone(), Arc::new(Mutex::new(agent)));
        let (event_tx, mut events) = mpsc::unbounded_channel();
        server
            .swarm_state
            .members
            .write()
            .await
            .insert(id.clone(), member(&id, event_tx));
        let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
        assert!(run_live_turn_if_idle(&id, &wake, None, &server.sessions, context(&server)).await);
        assert!(server_owned_limit(&mut events).await);
        id
    });
    assert_eq!(provider.calls(), 1);
    let state = usage_limit_resume::pending_state(&id).unwrap().unwrap();
    assert!(state.transcript.is_some() && !state.in_flight);
    (id, state)
}

struct Attached {
    events: mpsc::UnboundedReceiver<ServerEvent>,
    agent: Arc<Mutex<Agent>>,
}

/// A client's fresh connection attaches `id`, as `session/load` over ACP does.
async fn attach(server: &Server, id: &str) -> Attached {
    let connection = format!("conn-{}", uuid::Uuid::new_v4());
    let provider = server.provider.clone();
    let mut registry = Registry::new(provider.clone()).await;
    let temporary = Agent::new(provider.clone(), registry.clone());
    let mut current = temporary.session_id().to_string();
    let source = Arc::new(Mutex::new(temporary));
    server
        .sessions
        .write_for_test()
        .await
        .insert(current.clone(), source.clone());
    let (event_tx, mut events) = mpsc::unbounded_channel();
    server
        .swarm_state
        .members
        .write()
        .await
        .insert(current.clone(), member(&current, event_tx.clone()));
    let connections = Arc::new(RwLock::new(HashMap::from([(
        connection.clone(),
        ClientConnectionInfo {
            client_id: connection.clone(),
            session_id: current.clone(),
            client_instance_id: None,
            debug_client_id: None,
            connected_at: Instant::now(),
            last_seen: Instant::now(),
            is_processing: false,
            current_tool_name: None,
            terminal_env: Vec::new(),
            supports_user_response: false,
            ask_user_tx: None,
            disconnect_tx: mpsc::unbounded_channel().0,
        },
    )])));
    let (writer, mut peer) = test_writer().unwrap();
    // The history overfills the socket buffer when no client reads it.
    tokio::spawn(async move { tokio::io::copy(&mut peer, &mut tokio::io::sink()).await });
    let agent = handle_resume_session(
        44,
        id.into(),
        false,
        None,
        None,
        false,
        None,
        true,
        &mut false,
        &mut current,
        &connection,
        &source,
        &provider,
        &mut registry,
        &server.sessions,
        &server.shutdown_signals,
        &server.soft_interrupt_queues,
        &connections,
        &Arc::new(RwLock::new(ClientDebugState::default())),
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        &FileTouchService::new(),
        &Default::default(),
        &Default::default(),
        &server.swarm_state.plans,
        &server.swarm_state.coordinators,
        &Arc::new(RwLock::new(1)),
        &writer,
        "test-server",
        "🌿",
        &event_tx,
        &Arc::new(crate::mcp::SharedMcpPool::from_default_config()),
        &server.event_history,
        &server.event_counter,
        &server.swarm_event_tx,
        false,
        true,
    )
    .await
    .unwrap();
    assert_eq!(current, id);
    // The attach reply. A restored turn may already interleave with it.
    let mut held = Vec::new();
    loop {
        match events.recv().await.unwrap() {
            ServerEvent::Done { id: 44 } => break,
            event => held.push(event),
        }
    }
    for event in held {
        event_tx.send(event).unwrap();
    }
    Attached { events, agent }
}

async fn next(events: &mut mpsc::UnboundedReceiver<ServerEvent>) -> ServerEvent {
    tokio::time::timeout(DAY, events.recv())
        .await
        .expect("the session stays silent")
        .unwrap()
}

/// Next terminal of a server turn: true for a limit the server resumes itself.
async fn server_owned_limit(events: &mut mpsc::UnboundedReceiver<ServerEvent>) -> bool {
    loop {
        let ServerEvent::TurnEvent { event, .. } = next(events).await else {
            continue;
        };
        match *event {
            ServerEvent::Error { server_resumes, .. } => return server_resumes,
            ServerEvent::Done { .. } => return false,
            _ => {}
        }
    }
}

/// Advance in steps so every timer of the driver fires in order.
async fn pass(time: Duration) {
    for _ in 0..8 {
        tokio::time::sleep(time / 8).await;
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }
}

fn user_texts(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } if !text.contains("<system-reminder>") => {
                Some(text.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn parked_wake_resumes_once_after_restart_and_reattach() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let (id, parked) = park_wake(&provider);
    let (session, calls) = (id.clone(), provider.clone());
    daemon(&provider, move |server| async move {
        server.recover_headless_sessions_on_startup().await;
        pass(Duration::from_secs(60)).await;
        assert_eq!(calls.calls(), 1, "startup alone replays nothing");

        let mut first = attach(&server, &session).await;
        assert!(server_owned_limit(&mut first.events).await);
        // A second client of the live session must not start a second runner.
        let _second = attach(&server, &session).await;
        let restored = usage_limit_resume::pending_state(&session)
            .unwrap()
            .unwrap();
        assert_eq!(restored.generation, parked.generation);
        assert_eq!(restored.resume_at, parked.resume_at);

        pass(RESET - Duration::from_secs(300)).await;
        assert_eq!(calls.calls(), 1, "never before the recorded reset");
        assert!(
            !server_owned_limit(&mut first.events).await,
            "the retry ends the turn"
        );
        pass(3 * DAY).await;
        assert_eq!(calls.calls(), 2, "one retry");
        assert!(!usage_limit_resume::has_pending_resume(&session));
        let requests = calls.requests.lock().unwrap();
        assert_eq!(
            user_texts(&requests[1]),
            user_texts(&requests[0]),
            "the retry adds no prompt"
        );
    });
    // Finished work stays finished on the next restart.
    let calls = provider.clone();
    daemon(&provider, move |server| async move {
        let _client = attach(&server, &id).await;
        pass(3 * DAY).await;
        assert_eq!(calls.calls(), 2);
    });
}

/// Clients end a turn at its limit error, so the retry has to announce itself.
#[test]
fn retry_announces_its_turn_before_its_output() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let (id, _) = park_wake(&provider);
    daemon(&provider, move |server| async move {
        let mut client = attach(&server, &id).await;
        assert!(server_owned_limit(&mut client.events).await);
        let announced = loop {
            match next(&mut client.events).await {
                ServerEvent::TurnStarted { identity } => break identity,
                ServerEvent::TurnEvent { event, .. } => {
                    assert!(
                        !matches!(*event, ServerEvent::TextDelta { .. }),
                        "{event:?}"
                    );
                }
                _ => {}
            }
        };
        loop {
            if let ServerEvent::TurnEvent {
                identity, event, ..
            } = next(&mut client.events).await
                && matches!(*event, ServerEvent::TextDelta { .. })
            {
                assert_eq!(identity, announced);
                break;
            }
        }
    });
}

#[test]
fn second_restart_keeps_the_charged_budget() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(2);
    let (id, _) = park_wake(&provider);
    let session = id.clone();
    daemon(&provider, move |server| async move {
        let mut client = attach(&server, &session).await;
        assert!(server_owned_limit(&mut client.events).await);
        assert!(
            server_owned_limit(&mut client.events).await,
            "limited again"
        );
    });
    assert_eq!(provider.calls(), 2);
    let state = usage_limit_resume::pending_state(&id).unwrap().unwrap();
    assert_eq!(state.quota_resumes_used, 1);
    let calls = provider.clone();
    daemon(&provider, move |server| async move {
        let mut client = attach(&server, &id).await;
        assert!(server_owned_limit(&mut client.events).await);
        assert!(!server_owned_limit(&mut client.events).await);
        pass(3 * DAY).await;
        assert_eq!(calls.calls(), 3);
    });
}

#[test]
fn stop_and_new_message_after_reattach_replace_the_restored_wait() {
    for stop in [true, false] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = ClaudeProvider::new(1);
        let (id, _) = park_wake(&provider);
        let calls = provider.clone();
        daemon(&provider, move |server| async move {
            let mut client = attach(&server, &id).await;
            assert!(server_owned_limit(&mut client.events).await);
            let expected = if stop {
                swarm::cancel_session_turn(&id).await;
                1
            } else {
                // What `client_lifecycle_turns` does for a user message.
                let _replacement = usage_limit_resume::cancel_pending_resume_for_replacement(&id)
                    .expect("the message replaces the wait");
                let release = client.agent.lock().await.turn_release_signal();
                let lease = tokio::time::timeout(Duration::from_secs(5), release.claim())
                    .await
                    .expect("the restored turn lets go at once")
                    .unwrap();
                drop(lease);
                let (events, _rx) = mpsc::unbounded_channel();
                client
                    .agent
                    .lock()
                    .await
                    .run_once_streaming_mpsc("a new message", vec![], None, events)
                    .await
                    .unwrap();
                2
            };
            pass(3 * DAY).await;
            assert_eq!(calls.calls(), expected, "stop={stop}");
            assert!(!usage_limit_resume::has_pending_resume(&id));
        });
    }
}

#[path = "parked_wait_refusals.rs"]
mod refusals;
