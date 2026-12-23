// Purpose: Build isolated daemon fixtures and check presence cleanup, retention settings, file overlap and naming.
// Invariants: Restore environment overrides and keep successor daemon presence intact during session removal.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_notification_tests.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/background_wake_tests.rs
// ├── crates/jcode-app-core/src/server/configured_name.rs
// ├── crates/jcode-app-core/src/server/file_activity.rs
// ├── crates/jcode-app-core/src/server/live_wake_tests.rs
// ├── crates/jcode-app-core/src/server/mobile_local_tests.rs
// ├── crates/jcode-app-core/src/server/session_end_identity_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/startup_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/t3_delivery_tests.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: tokio_stream [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_notification_tests.rs
// ├── crates/jcode-app-core/src/server/background_wake_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/selection.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/visible.rs
// ├── crates/jcode-app-core/src/server/live_wake_tests.rs
// ├── crates/jcode-app-core/src/server/mobile_local_tests.rs
// ├── crates/jcode-app-core/src/server/model_refresh.rs
// ├── crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/server/session_end_identity_tests.rs
// ├── crates/jcode-app-core/src/server/startup_recovery_tests.rs
// └── crates/jcode-app-core/src/server/t3_delivery_tests.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use super::{
    FileAccess, Server, SessionInterruptQueues, SwarmMember, dispatch_background_task_completion,
    file_activity_scope_label, persist_swarm_state_snapshot, remove_session_entry,
};
use crate::agent::Agent;
use crate::bus::{
    BackgroundTaskCompleted, BackgroundTaskProgress, BackgroundTaskProgressEvent,
    BackgroundTaskProgressKind, BackgroundTaskProgressSource, BackgroundTaskStatus, FileOp,
    FileTouch,
};
use crate::message::{Message, Role, StreamEvent, ToolDefinition};
use crate::protocol::{NotificationType, ServerEvent};
use crate::provider::{EventStream, Provider};
use crate::tool::Registry;
use crate::tool::selfdev::ReloadContext;
use anyhow::Result;
use async_trait::async_trait;
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};
use tokio::time::timeout;

fn unwrap_test_turn_event(mut event: ServerEvent) -> ServerEvent {
    while let ServerEvent::TurnEvent { event: inner, .. } = event {
        event = *inner;
    }
    event
}

struct EnvGuard {
    prev_home: Option<OsString>,
    prev_runtime_dir: Option<OsString>,
    prev_socket: Option<OsString>,
}

pub(super) struct ScopedEnvVar {
    key: &'static str,
    prev: Option<OsString>,
}

fn file_access_with_summary(summary: Option<&str>) -> FileAccess {
    FileAccess {
        session_id: "session-peer".to_string(),
        op: FileOp::Edit,
        timestamp: Instant::now(),
        absolute_time: std::time::SystemTime::now(),
        intent: None,
        summary: summary.map(str::to_string),
        detail: None,
        added: 0,
        removed: 0,
    }
}

fn file_touch_with_summary(summary: Option<&str>) -> FileTouch {
    FileTouch {
        session_id: "session-current".to_string(),
        path: std::path::PathBuf::from("src/lib.rs"),
        op: FileOp::Edit,
        intent: None,
        summary: summary.map(str::to_string),
        detail: None,
        added: 0,
        removed: 0,
    }
}

#[test]
fn file_activity_scope_label_classifies_overlap() {
    let previous = file_access_with_summary(Some("edited lines 10-20"));
    let current = file_touch_with_summary(Some("edited lines 18-25"));
    assert_eq!(
        file_activity_scope_label(&previous, &current),
        "overlapping lines"
    );

    let current = file_touch_with_summary(Some("edited lines 30-40"));
    assert_eq!(
        file_activity_scope_label(&previous, &current),
        "same file, non-overlapping lines"
    );

    let current = file_touch_with_summary(None);
    assert_eq!(file_activity_scope_label(&previous, &current), "same file");
}

#[tokio::test]
async fn session_env_live_updates_cannot_recreate_destroyed_sessions() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().expect("create temporary JCODE_HOME");
    let _home_guard = ScopedEnvVar::set("JCODE_HOME", home.path());
    let sid = "session-env-live-update-cleanup";
    let agent = test_agent(Arc::new(StreamingMockProvider::default())).await;
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(sid.to_owned(), agent.clone())]),
    ));
    let env = HashMap::from([("SESSION_SECRET".into(), "original".into())]);
    super::set_live_session_env(&sessions, sid, env.clone())
        .await
        .unwrap();
    assert_eq!(crate::session_env::session_env(sid), env);
    let (update, removed) = tokio::join!(
        super::set_live_session_env(&sessions, sid, env.clone()),
        remove_session_entry(&sessions, sid),
    );
    let _ = update;
    assert!(Arc::ptr_eq(&removed.unwrap(), &agent));
    assert!(crate::session_env::session_env(sid).is_empty());
    assert!(
        super::set_live_session_env(&sessions, sid, env)
            .await
            .is_err()
    );
    assert!(crate::session_env::session_env(sid).is_empty());
}

#[tokio::test]
async fn removing_server_session_clears_active_pid_marker() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().expect("create temporary JCODE_HOME");
    let _home_guard = ScopedEnvVar::set("JCODE_HOME", home.path());
    let session_id = "session_marker_cleanup_test";
    crate::storage::register_active_pid(session_id, std::process::id());
    crate::session_env::set_session_env(
        session_id,
        HashMap::from([("LIFECYCLE_SECRET".into(), "cleanup-value".into())]),
    )
    .unwrap();

    let agent = test_agent(Arc::new(StreamingMockProvider::default())).await;
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.to_string(), agent.clone())]),
    ));
    let removed = remove_session_entry(&sessions, session_id).await;

    assert!(Arc::ptr_eq(&removed.unwrap(), &agent));
    assert!(crate::session_env::session_env(session_id).is_empty());
    assert!(!sessions.read().await.contains_key(session_id));
    assert!(
        !crate::storage::active_session_ids()
            .iter()
            .any(|id| id == session_id),
        "removing a live server session must also remove its presence marker"
    );
}

#[tokio::test]
async fn removing_server_session_preserves_successor_daemon_presence() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home_guard = ScopedEnvVar::set("JCODE_HOME", home.path());
    let agent = test_agent(Arc::new(StreamingMockProvider::default())).await;
    let id = agent.lock().await.session_id().to_owned();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(id.clone(), agent)]),
    ));
    crate::storage::register_active_pid(&id, std::process::id() + 1);
    assert!(remove_session_entry(&sessions, &id).await.is_some());
    assert!(super::another_daemon_owns_session(&id));
}

#[test]
fn private_server_retention_uses_a_smaller_debounced_budget() {
    let _lock = crate::storage::lock_test_env();
    let _threshold = jcode_env::EnvVarGuard::remove("JCODE_HEAP_RETENTION_TRIM_MB");
    let private = super::heap_retention_policy(true).unwrap();
    assert_eq!(private.threshold_bytes, 8 * 1024 * 1024);
    assert_eq!(private.check_interval, Duration::from_secs(20));
    assert_eq!(private.debounce, Duration::from_secs(15));

    let shared = super::heap_retention_policy(false).unwrap();
    assert_eq!(
        shared.threshold_bytes,
        crate::process_memory::DEFAULT_RETENTION_TRIM_THRESHOLD_BYTES
    );
    assert_eq!(shared.check_interval, Duration::from_secs(120));
    assert_eq!(shared.debounce, Duration::from_secs(60));
}

#[test]
fn private_server_retention_honors_explicit_thresholds_and_opt_out() {
    let _lock = crate::storage::lock_test_env();
    for temporary in [true, false] {
        for mb in [2, 64, 128] {
            let _threshold =
                jcode_env::EnvVarGuard::set("JCODE_HEAP_RETENTION_TRIM_MB", mb.to_string());
            let policy = super::heap_retention_policy(temporary).unwrap();
            assert_eq!(policy.threshold_bytes, mb * 1024 * 1024);
        }
        let _disabled = jcode_env::EnvVarGuard::set("JCODE_HEAP_RETENTION_TRIM_MB", "0");
        assert!(super::heap_retention_policy(temporary).is_none());
    }
}

#[test]
fn configured_server_name_normalizes_operator_labels() {
    assert_eq!(
        super::normalize_configured_server_name(" Mount Cloud/Fabian ").as_deref(),
        Some("mount-cloud-fabian")
    );
    assert_eq!(
        super::normalize_configured_server_name("john@example.com").as_deref(),
        Some("john-example.com")
    );
    assert_eq!(super::normalize_configured_server_name(" 🫥 "), None);
}

#[test]
fn server_identity_uses_configured_name() {
    let _guard = crate::storage::lock_test_env();
    let _server_name_guard = ScopedEnvVar::set("JCODE_SERVER_NAME", "env-name");
    let _server_display_name_guard = ScopedEnvVar::set("JCODE_SERVER_DISPLAY_NAME", "display-name");

    let server = Server::new_with_name(
        Arc::new(StreamingMockProvider::default()),
        Some("Mount Cloud/Fabian".to_string()),
    );

    assert_eq!(server.identity().name, "mount-cloud-fabian");
    assert!(
        server
            .identity()
            .id
            .starts_with("server_mount-cloud-fabian_")
    );
}

#[test]
fn server_identity_reads_name_from_env() {
    let _guard = crate::storage::lock_test_env();
    let _server_name_guard = ScopedEnvVar::set("JCODE_SERVER_NAME", "mount-cloud/john");
    let _server_display_name_guard = ScopedEnvVar::set("JCODE_SERVER_DISPLAY_NAME", "ignored");

    let server = Server::new_with_name(Arc::new(StreamingMockProvider::default()), None);

    assert_eq!(server.identity().name, "mount-cloud-john");
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        if let Some(value) = &self.prev_home {
            crate::env::set_var("JCODE_HOME", value);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
        if let Some(value) = &self.prev_runtime_dir {
            crate::env::set_var("JCODE_RUNTIME_DIR", value);
        } else {
            crate::env::remove_var("JCODE_RUNTIME_DIR");
        }
        if let Some(value) = &self.prev_socket {
            crate::env::set_var("JCODE_SOCKET", value);
        } else {
            crate::env::remove_var("JCODE_SOCKET");
        }
    }
}

impl ScopedEnvVar {
    pub(super) fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        // Config is cached with a recheck interval; config-backed env vars
        // such as JCODE_WAKE_MODE must be observed immediately.
        crate::config::invalidate_config_cache();
        Self { key, prev }
    }
}

impl Drop for ScopedEnvVar {
    fn drop(&mut self) {
        if let Some(value) = &self.prev {
            crate::env::set_var(self.key, value);
        } else {
            crate::env::remove_var(self.key);
        }
        crate::config::invalidate_config_cache();
    }
}

fn configure_test_env(root: &tempfile::TempDir) -> EnvGuard {
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let prev_runtime_dir = jcode_env::var_os("JCODE_RUNTIME_DIR");
    let prev_socket = jcode_env::var_os("JCODE_SOCKET");
    let home_dir = root.path().join("home");
    let runtime_dir = root.path().join("runtime");
    std::fs::create_dir_all(&home_dir).expect("create home dir");
    std::fs::create_dir_all(&runtime_dir).expect("create runtime dir");
    crate::env::set_var("JCODE_HOME", &home_dir);
    crate::env::set_var("JCODE_RUNTIME_DIR", &runtime_dir);
    crate::env::remove_var("JCODE_SOCKET");
    EnvGuard {
        prev_home,
        prev_runtime_dir,
        prev_socket,
    }
}

#[derive(Default, Clone)]
pub(super) struct StreamingMockProvider {
    html_offers: Arc<StdMutex<Vec<bool>>>,
    responses: Arc<StdMutex<Vec<Vec<StreamEvent>>>>,
}

impl StreamingMockProvider {
    fn queue_response(&self, response: Vec<StreamEvent>) {
        self.responses
            .lock()
            .expect("streaming mock response queue lock")
            .push(response);
    }
}

#[async_trait]
impl Provider for StreamingMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.html_offers
            .lock()
            .unwrap()
            .push(_tools.iter().any(|t| t.name == "inline_html"));
        let response = self
            .responses
            .lock()
            .expect("streaming mock response queue lock")
            .remove(0);
        Ok(Box::pin(tokio_stream::iter(response.into_iter().map(Ok))))
    }

    fn name(&self) -> &str {
        "test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

async fn test_agent(provider: Arc<dyn Provider>) -> Arc<Mutex<Agent>> {
    let registry = Registry::new(provider.clone()).await;
    Arc::new(Mutex::new(Agent::new(provider, registry)))
}

#[allow(clippy::type_complexity)]
fn empty_swarm_status_state() -> (
    Arc<RwLock<HashMap<String, std::collections::HashSet<String>>>>,
    Arc<RwLock<std::collections::VecDeque<super::SwarmEvent>>>,
    Arc<std::sync::atomic::AtomicU64>,
    broadcast::Sender<super::SwarmEvent>,
) {
    let (swarm_event_tx, _) = broadcast::channel(16);
    (
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(std::collections::VecDeque::new())),
        Arc::new(std::sync::atomic::AtomicU64::new(0)),
        swarm_event_tx,
    )
}

fn attached_swarm_member(
    session_id: &str,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> SwarmMember {
    SwarmMember {
        session_id: session_id.to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: None,
        swarm_enabled: false,
        status: "ready".to_string(),
        detail: None,
        friendly_name: Some("otter".to_string()),
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: false,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    }
}

fn persisted_headless_member(
    session_id: &str,
    swarm_id: &str,
    status: &str,
    detail: &str,
) -> SwarmMember {
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    SwarmMember {
        session_id: session_id.to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: Some(swarm_id.to_string()),
        swarm_enabled: true,
        status: status.to_string(),
        detail: Some(detail.to_string()),
        friendly_name: Some(session_id.to_string()),
        report_back_to_session_id: None,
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

#[path = "background_wake_tests.rs"]
mod background_wake;

#[path = "live_wake_tests.rs"]
mod live_wake;

#[path = "background_notification_tests.rs"]
mod background_notification;
#[path = "startup_recovery_tests.rs"]
mod startup_recovery;

#[path = "mobile_local_tests.rs"]
mod mobile_local;

#[path = "t3_delivery_tests.rs"]
mod t3_delivery_tests;

#[path = "session_end_identity_tests.rs"]
mod session_end_identity;
