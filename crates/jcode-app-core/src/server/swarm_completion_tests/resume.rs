// Purpose: Drive usage-limit retries with a deterministic provider and paused Tokio time.
// Invariants: Cancelled and superseded waits cannot restart an agent. The surviving turn retains its reservation.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/turn.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/usage_limit_resume.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[derive(Clone)]
struct ResumeProvider(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl crate::provider::Provider for ResumeProvider {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<crate::provider::EventStream> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Box::pin(futures::stream::iter(vec![
            Ok(crate::message::StreamEvent::TextDelta(
                "resumed successfully".into(),
            )),
            Ok(crate::message::StreamEvent::MessageEnd { stop_reason: None }),
        ])))
    }
    fn name(&self) -> &str {
        "resume-test"
    }
    fn fork(&self) -> Arc<dyn crate::provider::Provider> {
        Arc::new(self.clone())
    }
}

struct TestHome {
    previous: Option<std::ffi::OsString>,
    _home: tempfile::TempDir,
}

impl TestHome {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", home.path());
        Self {
            previous,
            _home: home,
        }
    }
}
impl Drop for TestHome {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            crate::env::set_var("JCODE_HOME", previous);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

async fn resume_agent(
    session_id: &str,
) -> (
    Arc<tokio::sync::Mutex<crate::agent::Agent>>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let provider: Arc<dyn crate::provider::Provider> = Arc::new(ResumeProvider(calls.clone()));
    let registry = crate::tool::Registry::new(provider.clone()).await;
    let session = crate::session::Session::create_with_id(session_id.to_string(), None, None);
    let mut agent = crate::agent::Agent::new_with_session(provider, registry, session, None);
    agent
        .append_user_context_message("resume this turn", vec![])
        .unwrap();
    (Arc::new(tokio::sync::Mutex::new(agent)), calls)
}

fn usage_limit() -> anyhow::Error {
    jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
        anyhow::anyhow!("Usage limit reached for this Claude account."),
        Some(std::time::Duration::from_secs(600)),
    )
}

#[tokio::test(start_paused = true)]
async fn cancelled_during_actual_usage_limit_wait_cannot_resume() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let mut fixture = Fixture::new();
    let publication = begin_turn_publication(&fixture.worker).await;
    let (agent, calls) = resume_agent(&fixture.worker).await;
    let held = agent.clone().lock_owned().await;
    let tx = fixture.worker_tx().await;
    let mut resume = Box::pin(
        super::super::super::usage_limit_resume::resume_turn_after_usage_limit_with_publication(
            agent.clone(),
            Some(held),
            &fixture.worker,
            usage_limit(),
            None,
            &tx,
            &fixture.swarm,
            &super::super::super::usage_limit_resume::no_wait_hook,
            Some(&publication),
            None,
        ),
    );
    tokio::task::yield_now().await;
    assert!(futures::poll!(resume.as_mut()).is_pending());
    assert!(super::super::super::usage_limit_resume::has_pending_resume(
        &fixture.worker
    ));
    assert!(
        agent.try_lock().is_ok(),
        "reservation is released while waiting"
    );
    let _ = terminal_events(&mut fixture.worker_rx);
    fixture.cancel().await;
    assert!(matches!(
        resume.await,
        super::super::super::usage_limit_resume::ResumeOutcome::Superseded
    ));
    tokio::time::advance(std::time::Duration::from_secs(10_000)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!super::super::super::usage_limit_resume::has_pending_resume(&fixture.worker));
    assert!(
        agent.try_lock().is_ok(),
        "cancelled retry releases its reservation"
    );
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "stopped"
    );
    assert!(matches!(
        terminal_events(&mut fixture.worker_rx).as_slice(),
        [ServerEvent::TurnStopped {
            reason: TurnStopReason::Interrupted,
            ..
        }]
    ));
}

#[tokio::test(start_paused = true)]
async fn superseded_actual_usage_limit_wait_cannot_restart_successor() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let fixture = Fixture::new();
    let old = begin_turn_publication(&fixture.worker).await;
    let (agent, calls) = resume_agent(&fixture.worker).await;
    let held = agent.clone().lock_owned().await;
    let tx = fixture.worker_tx().await;
    let mut resume = Box::pin(
        super::super::super::usage_limit_resume::resume_turn_after_usage_limit_with_publication(
            agent.clone(),
            Some(held),
            &fixture.worker,
            usage_limit(),
            None,
            &tx,
            &fixture.swarm,
            &super::super::super::usage_limit_resume::no_wait_hook,
            Some(&old),
            None,
        ),
    );
    tokio::task::yield_now().await;
    assert!(futures::poll!(resume.as_mut()).is_pending());
    assert!(super::super::super::usage_limit_resume::has_pending_resume(
        &fixture.worker
    ));
    let successor = begin_turn_publication(&fixture.worker).await;
    successor
        .publish_start(super::super::update_member_status(
            &fixture.worker,
            "running",
            None,
            &fixture.swarm.members,
            &fixture.swarm.swarms_by_id,
            None,
            None,
            None,
        ))
        .await;
    assert!(matches!(
        resume.await,
        super::super::super::usage_limit_resume::ResumeOutcome::Superseded
    ));
    tokio::time::advance(std::time::Duration::from_secs(10_000)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!super::super::super::usage_limit_resume::has_pending_resume(&fixture.worker));
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "running"
    );
}

#[tokio::test(start_paused = true)]
async fn uncancelled_actual_usage_limit_wait_resumes_with_reservation() {
    let _lock = crate::storage::lock_test_env();
    let _home = TestHome::new();
    let fixture = Fixture::new();
    let publication = begin_turn_publication(&fixture.worker).await;
    let (agent, calls) = resume_agent(&fixture.worker).await;
    let held = agent.clone().lock_owned().await;
    let tx = fixture.worker_tx().await;
    let mut resume = Box::pin(
        super::super::super::usage_limit_resume::resume_turn_after_usage_limit_with_publication(
            agent.clone(),
            Some(held),
            &fixture.worker,
            usage_limit(),
            None,
            &tx,
            &fixture.swarm,
            &super::super::super::usage_limit_resume::no_wait_hook,
            Some(&publication),
            None,
        ),
    );
    tokio::task::yield_now().await;
    assert!(futures::poll!(resume.as_mut()).is_pending());
    assert!(super::super::super::usage_limit_resume::has_pending_resume(
        &fixture.worker
    ));
    tokio::time::advance(std::time::Duration::from_secs(10_000)).await;
    let outcome = resume.await;
    let super::super::super::usage_limit_resume::ResumeOutcome::Completed {
        guard,
        completion_report,
    } = outcome
    else {
        panic!("uncancelled retry should complete");
    };
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(completion_report.as_deref(), Some("resumed successfully"));
    assert!(
        agent.try_lock().is_err(),
        "caller retains terminal-publication reservation"
    );
    drop(guard);
    assert!(agent.try_lock().is_ok());
    assert!(!super::super::super::usage_limit_resume::has_pending_resume(&fixture.worker));
}
