// Purpose: Exercise recovery of stored waits, reports and plan assignments through server startup.
// Invariants: Use isolated disk state and a recording provider. Preserve deadlines and stop precedence across capture.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless_durable_recovery_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests/queued_messages.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests/resume_and_cancel.rs
// ├── crates/jcode-app-core/src/server/headless_durable_recovery_tests/saved_work.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/policy.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: chrono [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: tokio_stream [test]
//! Durable disk input through the real Server startup recovery entrypoint.
#![allow(clippy::await_holding_lock)]
use crate::message::{ContentBlock, Message, Role, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, Provider};
use crate::server::usage_limit_resume::{self, ResumeKind, ResumeState};
use crate::server::*;
use crate::session::{Session, SessionStatus};
use crate::tool::Registry;
use anyhow::Result;
use async_trait::async_trait;
use std::ffi::OsString;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const SWARM: &str = "durable-startup-regression";
struct IsolatedEnv(Vec<(&'static str, Option<OsString>)>);
impl IsolatedEnv {
    fn new(root: &std::path::Path) -> Self {
        let values = [
            ("JCODE_HOME", root.join("home").into_os_string()),
            ("JCODE_RUNTIME_DIR", root.join("runtime").into_os_string()),
            ("JCODE_MEMORY_ENABLED", OsString::from("0")),
            ("JCODE_MEMORY_SIDECAR_ENABLED", OsString::from("0")),
        ];
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("runtime")).unwrap();
        let previous = values
            .into_iter()
            .map(|(key, value)| {
                let previous = jcode_env::var_os(key);
                crate::env::set_var(key, value);
                (key, previous)
            })
            .collect();
        crate::config::invalidate_config_cache();
        Self(previous)
    }
}
impl Drop for IsolatedEnv {
    fn drop(&mut self) {
        for (key, previous) in self.0.drain(..).rev() {
            match previous {
                Some(value) => crate::env::set_var(key, value),
                None => crate::env::remove_var(key),
            }
        }
        crate::config::invalidate_config_cache();
    }
}

#[derive(Default, Clone)]
struct RecordingProvider(Arc<StdMutex<Vec<Vec<Message>>>>);
impl RecordingProvider {
    fn calls(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}
#[async_trait]
impl Provider for RecordingProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        self.0.lock().unwrap().push(messages.to_vec());
        if messages.iter().any(|message| {
            message.content.iter().any(|block| {
                matches!(block, ContentBlock::Text { text, .. } if text.contains("followup-quota-wake"))
            })
        }) {
            let error = jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
                anyhow::anyhow!("Usage limit reached for this account"),
                Some(Duration::from_secs(7200)),
            );
            return Ok(Box::pin(tokio_stream::iter([Err(error)])));
        }
        Ok(Box::pin(tokio_stream::iter([
            Ok(StreamEvent::TextDelta("durable-startup-complete".into())),
            Ok(StreamEvent::MessageEnd { stop_reason: None }),
        ])))
    }
    fn name(&self) -> &str {
        "test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

fn seed(status: &str, waiting: bool, assigned: bool) -> Result<String> {
    let mut session = Session::create(None, Some("durable-worker".into()));
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "original-durable-assignment".into(),
            cache_control: None,
        }],
    );
    session.status = SessionStatus::Closed;
    session.save()?;
    let id = session.id.clone();
    let (event_tx, _) = mpsc::unbounded_channel();
    let member = SwarmMember {
        session_id: id.clone(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: Some(SWARM.into()),
        swarm_enabled: true,
        status: status.into(),
        detail: None,
        task_label: None,
        friendly_name: Some("durable-worker".into()),
        report_back_to_session_id: Some("durable-owner".into()),
        latest_completion_report: None,
        role: "agent".into(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: Default::default(),
    };
    let mut plan = VersionedPlan::new();
    if assigned {
        plan.items.push(crate::plan::PlanItem {
            id: "original-node".into(),
            content: "original-durable-assignment".into(),
            status: "running".into(),
            priority: "high".into(),
            assigned_to: Some(id.clone()),
            subsystem: None,
            file_scope: vec![],
            blocked_by: vec![],
        });
    }
    persist_swarm_state_snapshot(
        SWARM,
        assigned.then_some(&plan),
        Some("durable-owner"),
        &[member],
    );
    if waiting {
        let state = ResumeState {
            session_id: id.clone(),
            generation: "pre-daemon-restart".into(),
            resume_at: chrono::Utc::now() + chrono::Duration::hours(2),
            quota_resumes_used: 1,
            overload_resumes_used: 1,
            kind: ResumeKind::UsageLimit,
            system_reminder: Some("preserved original reminder".into()),
            in_flight: false,
            transcript: None,
            ran_tools: None,
            open_calls: None,
            margin: Default::default(),
            terminal: false,
        };
        // Seed exactly the durable wire format, with no in-memory ticket alive.
        let name: String = id
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let path = crate::storage::jcode_dir()?
            .join("provider-waits")
            .join(format!("{name}.json"));
        std::fs::create_dir_all(path.parent().unwrap())?;
        crate::storage::write_json(&path, &state)?;
        assert!(usage_limit_resume::pending_state(&id)?.is_some());
    }
    Ok(id)
}

async fn wait_status(server: &Server, id: &str, expected: &str) {
    for _ in crate::server::usage_limit_resume_tests::yields() {
        if server
            .swarm_state
            .members
            .read()
            .await
            .get(id)
            .is_some_and(|member| member.status == expected)
        {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!(
        "worker did not reach {expected}: {:?}",
        server
            .swarm_state
            .members
            .read()
            .await
            .get(id)
            .map(|member| member.status.clone())
    );
}
async fn settle() {
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
}
async fn resume_all(server: &Server) -> usize {
    let (tx, mut rx) = mpsc::unbounded_channel();
    crate::server::client_actions::handle_resume_all_sessions(
        8,
        &server.sessions,
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        &server.event_history,
        &server.event_counter,
        &server.swarm_event_tx,
        &tx,
        Some(&server.swarm_state),
    )
    .await;
    match rx.recv().await.unwrap() {
        crate::protocol::ServerEvent::ResumeAllResult { resumed, .. } => resumed,
        event => panic!("unexpected reply: {event:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn startup_disk_wait_preserves_deadline_transcript_and_single_plan_completion() -> Result<()>
{
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed("rate_limited", true, true)?;
    let deadline = usage_limit_resume::pending_state(&id)?.unwrap().resume_at;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    tokio::join!(
        server.recover_headless_sessions_on_startup(),
        server.recover_headless_sessions_on_startup()
    );
    wait_status(&server, &id, "rate_limited").await;
    assert_eq!(server.sessions.read().await.len(), 1);
    assert_eq!(provider.calls(), 0);
    assert_eq!(
        usage_limit_resume::pending_state(&id)?.unwrap().resume_at,
        deadline
    );
    assert_eq!(
        resume_all(&server).await,
        0,
        "manual sweep cannot bypass the original reset"
    );
    tokio::time::advance(Duration::from_secs(7190)).await;
    settle().await;
    assert_eq!(
        provider.calls(),
        0,
        "startup must not make an early provider request"
    );
    tokio::time::advance(Duration::from_secs(20)).await;
    wait_status(&server, &id, "ready").await;
    let agent = server.sessions.read().await[&id].clone();
    let agent = agent.lock().await;
    assert_eq!(agent.session_id(), id);
    assert_eq!(
        agent
            .messages()
            .iter()
            .filter(|message| message.role == Role::User && !message.content.iter().any(|block| matches!(block, crate::message::ContentBlock::Text { text, .. } if text.trim_start().starts_with("<system-reminder>"))))
            .count(),
        1,
        "durable resume must not append a synthetic user turn"
    );
    assert_eq!(
        agent
            .messages()
            .iter()
            .filter(|message| message
                .content_preview()
                .contains("original-durable-assignment"))
            .count(),
        1
    );
    drop(agent);
    assert_eq!(provider.calls(), 1);
    assert!(usage_limit_resume::pending_state(&id)?.is_none());
    let version = {
        let plans = server.swarm_state.plans.read().await;
        assert_eq!(plans[SWARM].items[0].status, "done");
        assert_eq!(
            plans[SWARM].items[0].assigned_to.as_deref(),
            Some(id.as_str())
        );
        assert!(
            plans[SWARM].task_progress["original-node"]
                .completed_at_unix_ms
                .is_some()
        );
        plans[SWARM].version
    };
    server.recover_headless_sessions_on_startup().await;
    assert_eq!(resume_all(&server).await, 0);
    assert_eq!(provider.calls(), 1);
    assert_eq!(
        server.swarm_state.plans.read().await[SWARM].version,
        version
    );
    Ok(())
}

#[tokio::test]
async fn startup_without_plan_persists_report_before_next_daemon() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed("running", false, false)?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    server.recover_headless_sessions_on_startup().await;
    wait_status(&server, &id, "ready").await;
    // The reservation outlives terminal snapshot publication.
    let agent = server.sessions.read().await[&id].clone();
    drop(agent.lock().await);
    let restarted = Server::new(provider.clone());
    restarted.recover_headless_sessions_on_startup().await;
    settle().await;
    assert_eq!(provider.calls(), 1);
    assert!(
        restarted.swarm_state.members.read().await[&id]
            .latest_completion_report
            .as_deref()
            .is_some_and(|report| report.contains("durable-startup-complete"))
    );
    assert!(!restarted.sessions.read().await.contains_key(&id));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn startup_disk_wait_respects_terminal_and_pause_precedence() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    for status in ["stopped", "completed", "done", "paused", "suspended"] {
        let root = tempfile::tempdir()?;
        let _env = IsolatedEnv::new(root.path());
        let id = seed(status, true, false)?;
        let provider = Arc::new(RecordingProvider::default());
        let server = Server::new(provider.clone());
        server.recover_headless_sessions_on_startup().await;
        assert!(!server.sessions.read().await.contains_key(&id));
        assert!(
            usage_limit_resume::pending_state(&id)?.is_none(),
            "{status} must cancel stale durable continuation"
        );
        assert_eq!(server.swarm_state.members.read().await[&id].status, status);
        tokio::time::advance(Duration::from_secs(7210)).await;
        settle().await;
        assert_eq!(provider.calls(), 0, "must never resurrect {status}");
    }
    Ok(())
}

async fn stop_during_capture(waiting: bool) -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::tempdir()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed(
        if waiting { "rate_limited" } else { "running" },
        waiting,
        true,
    )?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    // Freeze exactly after insertion, at recovered assignment capture.
    let plans = server.swarm_state.plans.write().await;
    let recovery = server.recover_headless_sessions_on_startup();
    tokio::pin!(recovery);
    tokio::select! {
        _ = &mut recovery => panic!("recovery must wait for assignment capture"),
        _ = async {
            loop {
                if server.sessions.read().await.contains_key(&id) { break; }
                tokio::task::yield_now().await;
            }
        } => {}
    }
    assert!(remove_session_entry(&server.sessions, &id).await.is_some());
    server.swarm_state.members.write().await.remove(&id);
    drop(plans);
    recovery.await;
    tokio::time::advance(Duration::from_secs(7210)).await;
    settle().await;
    assert_eq!(
        provider.calls(),
        0,
        "successful Stop must beat pending startup dispatch"
    );
    assert!(usage_limit_resume::pending_state(&id)?.is_none());
    assert!(!server.sessions.read().await.contains_key(&id));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn stop_after_startup_exposes_runtime_cancels_disk_wait() -> Result<()> {
    stop_during_capture(true).await
}

#[tokio::test(start_paused = true)]
async fn stop_after_startup_exposes_runtime_cancels_normal_continuation() -> Result<()> {
    stop_during_capture(false).await
}

#[path = "headless_durable_recovery_tests/queued_messages.rs"]
mod queued_messages;
#[path = "headless_durable_recovery_tests/resume_and_cancel.rs"]
mod resume_and_cancel;
#[path = "headless_durable_recovery_tests/saved_work.rs"]
mod saved_work;
