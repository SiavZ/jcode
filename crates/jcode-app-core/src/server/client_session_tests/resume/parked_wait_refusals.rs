// Purpose: Prove a reattach resumes no provider wait that is unproven, stale or owned by someone else.
// Invariants: Every refused record stays on disk, and a control case shows the same record would otherwise resume.
use super::*;
use crate::server::headless_recovery;

fn not_continued(event: &ServerEvent) -> bool {
    let ServerEvent::TurnEvent { event, .. } = event else {
        return false;
    };
    matches!(&**event, ServerEvent::Error { message, server_resumes: false, .. }
        if message.contains("was not continued"))
}

/// Every record that is not provably the current parked wait stays put, and
/// the client reads once that its turn was not continued.
#[test]
fn reattach_resumes_no_unproven_record() {
    type Edit = fn(&mut ResumeState, &mut Session);
    let cases: [(&str, Edit); 6] = [
        ("unbound", |state, _| state.transcript = None),
        ("in flight", |state, _| state.in_flight = true),
        ("terminal", |state, _| state.terminal = true),
        ("stale", |state, _| {
            state.resume_at = chrono::Utc::now() - chrono::Duration::hours(25)
        }),
        ("newer message", |_, session| {
            session.add_message(
                Role::User,
                vec![ContentBlock::Text {
                    text: "sent after the limit".into(),
                    cache_control: None,
                }],
            );
        }),
        ("rewound", |_, session| {
            let kept = session.messages[..1].to_vec();
            session.replace_messages(kept);
        }),
    ];
    let mut resumed = Vec::new();
    for (case, edit) in cases {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = ClaudeProvider::new(1);
        let (id, mut state) = park_wake(&provider);
        let mut session = Session::load(&id).unwrap();
        edit(&mut state, &mut session);
        session.save().unwrap();
        let waits = crate::storage::jcode_dir().unwrap().join("provider-waits");
        let record = std::fs::read_dir(waits).unwrap().next().unwrap().unwrap();
        crate::storage::write_json(&record.path(), &state).unwrap();
        let session = id.clone();
        let told = daemon(&provider, move |server| async move {
            let mut client = attach(&server, &session).await;
            pass(3 * DAY).await;
            let events = std::iter::from_fn(|| client.try_recv().ok());
            events.filter(|event| not_continued(event)).count()
        });
        if provider.calls() != 1 {
            resumed.push(case);
            continue;
        }
        let left = usage_limit_resume::pending_state(&id).unwrap();
        assert_eq!(left.is_some(), !state.terminal, "{case} keeps its record");
        assert_eq!(told, usize::from(!state.terminal), "{case} line");
    }
    assert!(resumed.is_empty(), "resumed {resumed:?}");
}

/// Stopped sessions and headless workers have their own owners.
#[test]
fn reattach_leaves_stopped_and_headless_members_alone() {
    for (status, headless) in [("stopped", false), ("suspended", false), ("ready", true)] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = ClaudeProvider::new(1);
        let (id, _) = park_wake(&provider);
        let calls = provider.clone();
        daemon(&provider, move |server| async move {
            let registry = Registry::new(server.provider.clone()).await;
            let session = Session::load(&id).unwrap();
            let agent = Arc::new(Mutex::new(Agent::new_with_session(
                server.provider.clone(),
                registry,
                session,
                None,
            )));
            let (event_tx, _events) = mpsc::unbounded_channel();
            let mut owned = member(&id, event_tx);
            owned.status = status.into();
            owned.is_headless = headless;
            let members = &server.swarm_state.members;
            members.write().await.insert(id.clone(), owned);
            let restore =
                || headless_recovery::restore_parked_wait_on_attach(&id, &agent, context(&server));
            assert!(!restore().await, "{status} headless={headless}");
            {
                let mut members = members.write().await;
                let member = members.get_mut(&id).unwrap();
                (member.status, member.is_headless) = ("ready".into(), false);
            }
            // A turn that owns the agent keeps it.
            let lease = agent.lock().await.claim_server_turn().unwrap();
            assert!(!restore().await, "another turn runs");
            drop(lease);
            assert!(restore().await, "control: only the member state refused");
            assert_eq!(calls.calls(), 1);
        });
    }
}
