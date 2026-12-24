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

/// The last client drops while the daemon lives on. Nobody pressed Stop, so the
/// wait goes on, and its request is sent once, with or without a new client.
#[test]
fn a_parked_wait_resumes_with_no_client_attached() {
    for (wait, returns) in [
        (Wait::Live, false),
        (Wait::Live, true),
        (Wait::Restored, false),
        (Wait::Restored, true),
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = ClaudeProvider::new(1);
        let id = session(&provider, wait);
        let calls = provider.clone();
        daemon(&provider, move |server| async move {
            let client = park(&server, &id, wait).await;
            drop((client.reader, client.writer));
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
            client.served.await.unwrap().unwrap();
            assert_eq!(server.sessions.read().await.contains_key(&id), returns);
            drop(again);
            let _third = Client::connect(&server, &id, &[]).await;
            pass(DAY).await;
            assert_eq!(calls.calls(), 2, "{wait:?} {returns}: answered once");
        });
    }
}

/// With its host gone a gated call would run unasked, so this session's wait
/// stays for the next attach.
#[test]
fn a_wait_whose_host_answers_approvals_stays_for_the_next_attach() {
    for wait in [Wait::Live, Wait::Restored] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = ClaudeProvider::new(1);
        let id = session(&provider, wait);
        let calls = provider.clone();
        daemon(&provider, move |server| async move {
            let mut client = park(&server, &id, wait).await;
            let gate = json!({"type":"set_tool_approval","id":7,"enabled":true});
            client.send(&gate.to_string()).await;
            let set = |event: &_| matches!(event, ServerEvent::ToolApprovalState { id: 7, .. });
            client.until(set).await;
            client.disconnect().await;
            pass(DAY).await;
            assert_eq!(calls.calls(), 1, "{wait:?}: ran with nobody to ask");
            let mut again = Client::connect(&server, &id, &[]).await;
            again.until(parked).await;
            pass(DAY).await;
            assert_eq!(calls.calls(), 2, "{wait:?}");
        });
    }
}
