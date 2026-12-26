// Purpose: Check tool recovery, owner reports, quota waits and background wakes using persisted workers.
// Invariants: Repeated sweeps must leave ready and stopped workers alone and avoid duplicate provider calls.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless_recovery_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/daemon_stop.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: tokio_stream [test]
//! Startup regressions: durable session/member input, real Server recovery,
//! recording provider. No credentials, builds, or shared daemon required.
//! Wire from server.rs with `#[cfg(test)] mod headless_recovery_tests;`.
#![allow(clippy::await_holding_lock)]

use super::*;
use crate::bus::{BackgroundTaskCompleted, BackgroundTaskStatus};
use crate::message::{ContentBlock, Message, Role, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, Provider};
use crate::session::{Session, SessionStatus};
use anyhow::Result;
use async_trait::async_trait;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

struct IsolatedEnv(Vec<(&'static str, Option<OsString>)>);
impl IsolatedEnv {
    fn new(root: &std::path::Path) -> Self {
        let values = [
            ("JCODE_HOME", root.join("home").into_os_string()),
            ("JCODE_RUNTIME_DIR", root.join("runtime").into_os_string()),
            ("JCODE_MEMORY_ENABLED", OsString::from("0")),
            ("JCODE_MEMORY_SIDECAR_ENABLED", OsString::from("0")),
            ("JCODE_WAKE_MODE", OsString::from("internal")),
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
struct RecordingProvider {
    requests: Arc<StdMutex<Vec<Vec<Message>>>>,
    replies: Arc<StdMutex<VecDeque<bool>>>, // true means a subscription limit
    gate: Option<Arc<tokio::sync::Semaphore>>,
}
impl RecordingProvider {
    fn limited_once() -> Self {
        let provider = Self::default();
        provider.replies.lock().unwrap().push_back(true);
        provider
    }
    fn calls(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}
#[async_trait]
impl Provider for RecordingProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.requests.lock().unwrap().push(messages.to_vec());
        if let Some(gate) = &self.gate {
            gate.acquire().await.expect("test gate stays open").forget();
        }
        if self.replies.lock().unwrap().pop_front().unwrap_or(false) {
            let error = jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
                anyhow::anyhow!("Usage limit reached for this account"),
                Some(Duration::from_secs(1)),
            );
            return Ok(Box::pin(tokio_stream::iter(vec![Err(error)])));
        }
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(StreamEvent::TextDelta(
                "recovery-completed-marker".to_string(),
            )),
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

fn member(id: &str, status: &str, owner: Option<&str>) -> SwarmMember {
    let (event_tx, _) = mpsc::unbounded_channel();
    SwarmMember {
        session_id: id.to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: Some("startup-regression-swarm".to_string()),
        swarm_enabled: true,
        status: status.to_string(),
        detail: None,
        friendly_name: Some(id.to_string()),
        report_back_to_session_id: owner.map(str::to_string),
        latest_completion_report: None,
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    }
}

fn seed_worker(status: &str, pending_tool: bool, interrupted: bool) -> Result<String> {
    let mut session = Session::create(None, Some("recovery-worker".to_string()));
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "original-work-marker".to_string(),
            cache_control: None,
        }],
    );
    if pending_tool {
        session.add_message(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: "pending-read".to_string(),
                name: "read".to_string(),
                input: serde_json::json!({"file_path": "/nonexistent-recovery-fixture"}),
                thought_signature: None,
            }],
        );
    }
    if interrupted {
        session.add_message(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "interrupted-tool".to_string(),
                content: "[Tool 'read' interrupted by server reload after 0.2s]".to_string(),
                is_error: Some(true),
            }],
        );
    }
    // Closed is intentional: the durable member is the only evidence that an
    // assistant tool_use was still in flight. The legacy detector misses it.
    session.status = SessionStatus::Closed;
    session.save()?;
    let worker = member(&session.id, status, Some("recovery-owner"));
    persist_swarm_state_snapshot(
        "startup-regression-swarm",
        None,
        Some("recovery-owner"),
        &[worker],
    );
    Ok(session.id)
}

async fn wait_terminal(server: &Server, id: &str) -> String {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = server.swarm_state.members.read().await[id].status.clone();
            if matches!(status.as_str(), "ready" | "failed" | "stopped") {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("startup worker must reach a terminal status")
}

#[tokio::test]
async fn startup_recovers_pending_assistant_tool_use_without_reload_marker() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_worker("running", true, false)?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    server.recover_headless_sessions_on_startup().await;
    assert_eq!(wait_terminal(&server, &id).await, "ready");
    assert_eq!(
        provider.calls(),
        1,
        "a durable running member must resume even when the transcript ends in assistant tool_use and SessionStatus is Closed"
    );
    let requests = provider.requests.lock().unwrap();
    assert!(requests[0].iter().any(|m| m.content.iter().any(|block| matches!(block, ContentBlock::Text { text, .. } if text.contains("original-work-marker")))));
    Ok(())
}

#[tokio::test]
async fn startup_completion_retains_report_and_notifies_owner() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_worker("running", false, true)?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut owner = member("recovery-owner", "ready", None);
    owner.is_headless = false;
    owner.role = "coordinator".to_string();
    owner.event_tx = tx;
    server
        .swarm_state
        .members
        .write()
        .await
        .insert(owner.session_id.clone(), owner);
    server.recover_headless_sessions_on_startup().await;
    assert_eq!(wait_terminal(&server, &id).await, "ready");
    let report = server.swarm_state.members.read().await[&id]
        .latest_completion_report
        .clone();
    assert!(
        report.is_some_and(|text| text.contains("recovery-completed-marker")),
        "startup completion must retain the recovered assistant output as the worker completion report"
    );
    let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(events.iter().any(|event| matches!(event, crate::protocol::ServerEvent::Notification { message, .. } if message.contains("recovery-completed-marker"))), "owner must receive the recovered completion report, not just an empty ready notification: {events:?}");
    assert_eq!(provider.calls(), 1);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn startup_usage_limit_waits_then_resumes_same_worker_once() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_worker("rate_limited", false, true)?;
    let provider = Arc::new(RecordingProvider::limited_once());
    let server = Server::new(provider.clone());
    server.recover_headless_sessions_on_startup().await;
    for _ in crate::server::usage_limit_resume_tests::yields() {
        let status = server.swarm_state.members.read().await[&id].status.clone();
        assert_ne!(
            status, "failed",
            "quota during startup recovery must enter the ordinary server-owned retry path"
        );
        if status == "rate_limited" {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(
        server.swarm_state.members.read().await[&id].status,
        "rate_limited"
    );
    assert_eq!(provider.calls(), 1);
    tokio::time::advance(Duration::from_secs(40)).await;
    assert_eq!(wait_terminal(&server, &id).await, "ready");
    assert_eq!(
        provider.calls(),
        2,
        "one limited call and exactly one same-session continuation"
    );
    let sessions = server.sessions.read().await;
    let agent = sessions[&id].lock().await;
    assert_eq!(agent.session_id(), id);
    assert_eq!(
        agent
            .messages()
            .iter()
            .filter(|message| message.role == Role::User
                && message.content_preview().contains("original-work-marker"))
            .count(),
        1,
        "continuation must not replay the original user message"
    );
    Ok(())
}

#[tokio::test]
async fn restored_worker_accepts_background_completion_wake() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_worker("running", false, true)?;
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    server.recover_headless_sessions_on_startup().await;
    assert_eq!(wait_terminal(&server, &id).await, "ready");
    let task = BackgroundTaskCompleted {
        task_id: "restored-wake-marker".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: id.clone(),
        status: BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "completed after restart".to_string(),
        output_file: root.path().join("unused-output"),
        duration_secs: 1.0,
        notify: true,
        wake: true,
    };
    dispatch_background_task_completion(
        &task,
        &server.sessions,
        &server.soft_interrupt_queues,
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        &server.event_history,
        &server.event_counter,
        &server.swarm_event_tx,
    )
    .await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while provider.calls() < 2 { tokio::task::yield_now().await; }
    }).await.expect("a restored headless worker needs a usable live event sink so wake dispatch does not treat it as an external/detached session");
    assert_eq!(wait_terminal(&server, &id).await, "ready");
    assert_eq!(provider.calls(), 2);
    let requests = provider.requests.lock().unwrap();
    assert!(requests[1].iter().any(|m| m.content.iter().any(|block| matches!(block, ContentBlock::Text { text, .. } if text.contains("restored-wake-marker")))));
    Ok(())
}

#[tokio::test]
async fn repeated_startup_sweeps_resume_once_and_leave_ready_and_stopped_workers_alone()
-> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let root = tempfile::TempDir::new()?;
    let _env = IsolatedEnv::new(root.path());
    let id = seed_worker("running", false, true)?;
    let mut ready = Session::create(None, Some("already-ready".to_string()));
    ready.save()?;
    let mut stopped = Session::create(None, Some("cancelled-worker".to_string()));
    stopped.save()?;
    persist_swarm_state_snapshot(
        "startup-regression-swarm",
        None,
        Some("recovery-owner"),
        &[
            member(&id, "running", Some("recovery-owner")),
            member(&ready.id, "ready", Some("recovery-owner")),
            member(&stopped.id, "stopped", Some("recovery-owner")),
        ],
    );
    let provider = Arc::new(RecordingProvider::default());
    let server = Server::new(provider.clone());
    tokio::join!(
        server.recover_headless_sessions_on_startup(),
        server.recover_headless_sessions_on_startup()
    );
    assert_eq!(wait_terminal(&server, &id).await, "ready");
    server.recover_headless_sessions_on_startup().await;
    assert_eq!(provider.calls(), 1);
    let sessions = server.sessions.read().await;
    assert!(!sessions.contains_key(&ready.id));
    assert!(!sessions.contains_key(&stopped.id));
    let members = server.swarm_state.members.read().await;
    assert_eq!(members[&ready.id].status, "stopped");
    assert_eq!(members[&stopped.id].status, "stopped");
    Ok(())
}

#[path = "headless_recovery_tests/daemon_stop.rs"]
mod daemon_stop;
#[path = "headless_recovery_tests/reconnect.rs"]
mod reconnect;
