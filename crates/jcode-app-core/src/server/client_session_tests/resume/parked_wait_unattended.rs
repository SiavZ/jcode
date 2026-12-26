// Purpose: Prove what becomes of a parked wait whose client drops or closes the session.
// Invariants: Requests cross the real client loop, and every request the provider got is counted.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session_tests/resume/parked_wait_unattended.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session_tests/resume/parked_wait_unattended.rs
use super::*;

/// A session parked while `client` is attached.
async fn park(server: &Server, id: &str, wait: Wait) -> Client {
    let mut client = Client::connect(server, id, &[]).await;
    if wait == Wait::Live {
        client.until(done(1)).await;
        let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
        assert!(run_live_turn_if_idle(id, &wake, None, &server.sessions, context(server)).await);
    }
    client.until(parked).await;
    client
}

fn done(wanted: u64) -> impl Fn(&ServerEvent) -> bool {
    move |event| matches!(event, ServerEvent::Done { id } if *id == wanted)
}

fn session(provider: &Arc<ClaudeProvider>, wait: Wait) -> String {
    match wait {
        Wait::Live => idle_session(),
        _ => park_wake(provider).0,
    }
}

/// The last client drops while the daemon lives on, or a restarted daemon has
/// none at all. Nobody pressed Stop and no host is responsible, so the wait goes
/// on, and its request is sent once, with or without a new client.
#[test]
fn a_parked_wait_resumes_with_no_client_attached() {
    for (wait, returns) in [
        (Wait::Live, false),
        (Wait::Live, true),
        (Wait::Restored, false),
        (Wait::Restored, true),
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        // The session is from after Jcode began to note hosts.
        crate::tool::client_approval::sweep_notes().unwrap();
        let provider = ClaudeProvider::new(1);
        let id = session(&provider, wait);
        let calls = provider.clone();
        daemon(&provider, move |server| async move {
            let client = if wait == Wait::Restored && !returns {
                server.recover_headless_sessions_on_startup().await;
                None
            } else {
                let client = park(&server, &id, wait).await;
                drop((client.reader, client.writer));
                Some(client.served)
            };
            pass(Duration::from_secs(2)).await;
            assert_eq!(calls.calls(), 1);
            let again = if returns {
                let mut again = Client::connect(&server, &id, &[]).await;
                again.until(parked).await;
                Some(again)
            } else {
                None
            };
            pass(DAY).await;
            assert_eq!(calls.calls(), 2, "{wait:?} {returns}");
            if let Some(served) = client {
                served.await.unwrap().unwrap();
            }
            assert_eq!(server.sessions.read().await.contains_key(&id), returns);
            drop(again);
            let _third = Client::connect(&server, &id, &[]).await;
            pass(DAY).await;
            assert_eq!(calls.calls(), 2, "{wait:?} {returns}: answered once");
        });
    }
}

/// From now on `client` answers the session's tool approvals, as T3 Code does.
async fn host(client: &mut Client) {
    let gate = json!({"type":"set_tool_approval","id":7,"enabled":true});
    client.send(&gate.to_string()).await;
    let set = |event: &_| matches!(event, ServerEvent::ToolApprovalState { id: 7, .. });
    client.until(set).await;
}

/// With its host gone a gated call would only be refused, so this session's
/// wait stays until a host answers again.
#[test]
fn a_wait_whose_host_answers_approvals_stays_for_the_next_host() {
    for wait in [Wait::Live, Wait::Restored] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = ClaudeProvider::new(1);
        let id = session(&provider, wait);
        let calls = provider.clone();
        daemon(&provider, move |server| async move {
            let mut client = park(&server, &id, wait).await;
            host(&mut client).await;
            client.disconnect().await;
            pass(DAY).await;
            assert_eq!(calls.calls(), 1, "{wait:?}: ran with nobody to ask");
            let mut again = Client::connect(&server, &id, &[]).await;
            again.until(parked).await;
            pass(DAY).await;
            assert_eq!(calls.calls(), 1, "{wait:?}: a client that does not answer");
            host(&mut again).await;
            pass(DAY).await;
            assert_eq!(calls.calls(), 2, "{wait:?}");
        });
    }
}

/// The host left first and a terminal last, in this daemon and in the next one.
#[test]
fn a_wait_stays_for_the_next_host_when_its_host_left_before_the_last_client() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let id = idle_session();
    for visitor in ["terminal", "restarted"] {
        let (id, calls) = (id.clone(), provider.clone());
        daemon(&provider, move |server| async move {
            let mut last = match visitor {
                "terminal" => {
                    let mut first = park(&server, &id, Wait::Live).await;
                    host(&mut first).await;
                    let last = Client::connect(&server, &id, &[]).await;
                    first.disconnect().await;
                    last
                }
                _ => Client::connect(&server, &id, &[]).await,
            };
            last.until(parked).await;
            last.disconnect().await;
            pass(DAY).await;
            assert_eq!(calls.calls(), 1, "{visitor}: ran with nobody to ask");
        });
    }
    let calls = provider.clone();
    daemon(&provider, move |server| async move {
        let mut again = Client::connect(&server, &id, &[]).await;
        again.until(parked).await;
        host(&mut again).await;
        pass(DAY).await;
        assert_eq!(calls.calls(), 2, "the next host takes it up");
    });
}

/// A host that looks in on a wait which goes on unattended takes it over.
#[test]
fn a_host_that_visits_an_unattended_wait_keeps_it_for_the_next_host() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let id = idle_session();
    let calls = provider.clone();
    daemon(&provider, move |server| async move {
        let first = park(&server, &id, Wait::Live).await;
        drop((first.reader, first.writer));
        pass(Duration::from_secs(2)).await;
        let mut visitor = Client::connect(&server, &id, &[]).await;
        visitor.until(parked).await;
        host(&mut visitor).await;
        visitor.disconnect().await;
        first.served.await.unwrap().unwrap();
        pass(DAY).await;
        assert_eq!(calls.calls(), 1, "ran with nobody to ask");
        let mut again = Client::connect(&server, &id, &[]).await;
        again.until(parked).await;
        host(&mut again).await;
        pass(DAY).await;
        assert_eq!(calls.calls(), 2);
    });
}

/// Like Stop, a close ends a continuation that runs with no client attached.
#[test]
fn closing_a_session_nobody_shows_ends_its_continuation_for_good() {
    use crate::server::reload_recovery::{self as store, recovery_turns};
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeProvider::new(1);
    let id = idle_session();
    let directive = crate::tool::selfdev::ReloadRecoveryDirective {
        continuation_message: "continue".into(),
        ..Default::default()
    };
    let role = store::ReloadRecoveryRole::InterruptedPeer;
    store::persist_intent("reload-1", &id, role, directive, "reload").unwrap();
    daemon(&provider, move |server| async move {
        let turn = crate::protocol::TurnIdentity {
            runtime_generation: "test".into(),
            turn_id: 1,
        };
        recovery_turns::accepted(&id, &turn, false, Some("continue"), "test");
        let close = json!({"type":"cancel","id":9,"close":id}).to_string();
        Client::open(&server, &close).await.until(done(9)).await;
        recovery_turns::ended(&id, &turn, false);
        let mut client = Client::connect(&server, &id, &[]).await;
        let offer = |event: &ServerEvent| match event {
            ServerEvent::History {
                reload_recovery, ..
            } => {
                let open = reload_recovery.as_ref().is_some_and(|d| !d.accepted);
                assert!(!open, "offered again after the close");
                true
            }
            _ => false,
        };
        client.until(offer).await;
    });
}

/// `session/close` over the session's own connection, or, when the bridge has
/// not loaded it, over a new one. Another attached client keeps its wait.
#[test]
fn closing_a_session_leaves_the_wait_to_another_attached_client() {
    for (other, loaded) in [(true, true), (true, false), (false, true), (false, false)] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = ClaudeProvider::new(1);
        let id = idle_session();
        let calls = provider.clone();
        daemon(&provider, move |server| async move {
            let mut owner = park(&server, &id, Wait::Live).await;
            let close = json!({"type":"cancel","id":9,"close":id}).to_string();
            if loaded && other {
                let mut closing = Client::connect(&server, &id, &[]).await;
                closing.until(done(1)).await;
                closing.send(&close).await;
                closing.disconnect().await;
            } else if loaded {
                owner.send(&close).await;
            } else {
                if !other {
                    drop((owner.reader, owner.writer));
                    pass(Duration::from_secs(2)).await;
                    owner = Client::open(&server, &close).await;
                    owner.until(done(9)).await;
                } else {
                    Client::open(&server, &close).await.until(done(9)).await;
                }
            }
            pass(DAY).await;
            let sent = if other { 2 } else { 1 };
            assert_eq!(calls.calls(), sent, "other={other} loaded={loaded}");
            assert!(!usage_limit_resume::has_pending_resume(&id));
            drop(owner);
        });
    }
}
