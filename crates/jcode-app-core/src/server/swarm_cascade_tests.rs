// Purpose: Exercise cancellation of spawned workers, including durable quota waits with no active signal.
// Invariants: Exclude unrelated sessions, terminate cyclic traversal and preserve the original plan across reload.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// └── crates/jcode-app-core/src/server/swarm_completion_tests.rs
//! Interrupting a coordinator stops the workers it spawned.

#[allow(
    clippy::await_holding_lock,
    reason = "test environment guard serializes process globals across async assertions"
)]
#[tokio::test]
async fn cancelling_a_coordinator_cancels_waiting_descendant_without_active_turn() {
    let _lock = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntime::new();
    let id = format!("cascade-quota-{}", crate::id::new_id("wait"));
    let parent = format!("{id}-parent");
    let (mut worker, _events) = member(&id, Some(&parent));
    worker.status = "rate_limited".to_string();
    // Other tests save a "swarm-1" to whatever runtime folder is set.
    let swarm = format!("{id}-swarm");
    worker.swarm_id = Some(swarm.clone());
    let members = Arc::new(RwLock::new(HashMap::from([(id.clone(), worker)])));
    let swarms = Arc::new(RwLock::new(HashMap::new()));
    let mut plan = crate::server::VersionedPlan::new();
    plan.items.push(crate::plan::PlanItem {
        id: "original-task".into(),
        content: "preserve original assignment".into(),
        status: "running".into(),
        priority: "normal".into(),
        assigned_to: Some(id.clone()),
        subsystem: None,
        file_scope: vec![],
        blocked_by: vec![],
    });
    crate::server::swarm_persistence::persist_swarm_state(
        &swarm,
        Some(&plan),
        Some(&parent),
        &[members.read().await[&id].clone()],
    );
    let ticket = crate::server::usage_limit_resume::register_pending_resume(&id);
    let stopped =
        cancel_spawned_descendant_turns(&parent, &members, &swarms, None, None, None).await;
    assert_eq!(stopped, vec![id.clone()], "a quota wait is unfinished work");
    assert!(!crate::server::usage_limit_resume::has_pending_resume(&id));
    assert_eq!(members.read().await[&id].status, "stopped");
    let recovered = crate::server::swarm_persistence::load_runtime_state();
    assert_eq!(
        recovered.members[&id].status, "stopped",
        "a second process must not resurrect the canceled worker"
    );
    assert_eq!(
        recovered.plans[&swarm].items[0].content,
        "preserve original assignment"
    );
    assert!(
        !ticket.wait(std::time::Duration::ZERO).await,
        "stopped worker cannot retry"
    );
}

use super::{cancel_active_turns, cancel_spawned_descendant_turns, swarm_descendants};

/// The coordinator's client is told when the disk keeps a stopped worker's
/// wait, and stopping again ends it.
#[cfg(unix)]
#[allow(
    clippy::await_holding_lock,
    reason = "test environment guard serializes process globals across async assertions"
)]
#[tokio::test]
async fn a_worker_stop_the_disk_refuses_is_told_to_the_coordinator() {
    use crate::server::usage_limit_resume as resume;
    use std::os::unix::fs::PermissionsExt;
    let _lock = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntime::new();
    let home = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let id = format!("cascade-disk-{}", crate::id::new_id("wait"));
    let parent = format!("{id}-parent");
    let (coordinator, mut told) = member(&parent, None);
    let (worker, _events) = member(&id, Some(&parent));
    let members = HashMap::from([(parent.clone(), coordinator), (id.clone(), worker)]);
    let members = Arc::new(RwLock::new(members));
    let swarms = Arc::new(RwLock::new(HashMap::new()));
    let state = resume::ResumeState {
        session_id: id.clone(),
        generation: "parked".into(),
        resume_at: chrono::Utc::now() + chrono::Duration::hours(2),
        quota_resumes_used: 0,
        overload_resumes_used: 0,
        kind: resume::ResumeKind::UsageLimit,
        system_reminder: None,
        in_flight: false,
        transcript: None,
        ran_tools: None,
        open_calls: None,
        margin: Default::default(),
        terminal: false,
    };
    let _ticket = resume::register_durable_resume(&state, None)
        .unwrap()
        .unwrap();
    let waits = home.path().join("provider-waits");
    for (mode, refused) in [(0o500, true), (0o700, false)] {
        std::fs::set_permissions(&waits, std::fs::Permissions::from_mode(mode)).unwrap();
        let stopped =
            cancel_spawned_descendant_turns(&parent, &members, &swarms, None, None, None).await;
        assert_eq!(stopped, vec![id.clone()]);
        let notices = std::iter::from_fn(|| told.try_recv().ok()).filter(|event| {
            matches!(event, crate::protocol::ServerEvent::Notification { from_session, message, .. }
                if *from_session == id && message.contains("Stop it again"))
        });
        assert_eq!(notices.count(), usize::from(refused));
        assert_eq!(resume::has_pending_resume(&id), refused);
    }
}

/// Field reports: files kept appearing in a stopped worker's directory minutes
/// after `swarm stop`, because stop dropped the handles without cancelling.
#[test]
fn stop_cancels_only_the_target_sessions_running_turns() {
    let target = format!("stop-target-{}", std::process::id());
    let other = format!("stop-other-{}", std::process::id());
    let target_signal = InterruptSignal::new();
    let other_signal = InterruptSignal::new();
    let _target_turn =
        crate::turn_cancel_registry::register_active_turn(&target, target_signal.clone());
    let _other_turn =
        crate::turn_cancel_registry::register_active_turn(&other, other_signal.clone());

    assert_eq!(cancel_active_turns(&target), 1);
    assert!(target_signal.is_set());
    assert!(!other_signal.is_set());
    assert_eq!(cancel_active_turns("stop-idle-session"), 0);
}
use crate::protocol::ServerEvent;
use crate::server::SwarmMember;
use jcode_agent_runtime::InterruptSignal;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{RwLock, mpsc};

struct IsolatedRuntime {
    previous: Option<std::ffi::OsString>,
    _temp: tempfile::TempDir,
}

impl IsolatedRuntime {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_RUNTIME_DIR");
        crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());
        Self {
            previous,
            _temp: temp,
        }
    }
}

impl Drop for IsolatedRuntime {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => crate::env::set_var("JCODE_RUNTIME_DIR", value),
            None => crate::env::remove_var("JCODE_RUNTIME_DIR"),
        }
    }
}

pub(super) fn member(
    session_id: &str,
    parent: Option<&str>,
) -> (SwarmMember, mpsc::UnboundedReceiver<ServerEvent>) {
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    (
        SwarmMember {
            session_id: session_id.to_string(),
            event_tx,
            event_txs: HashMap::new(),
            working_dir: None,
            swarm_id: Some("swarm-1".to_string()),
            swarm_enabled: true,
            status: "running".to_string(),
            detail: None,
            task_label: None,
            friendly_name: Some(session_id.to_string()),
            report_back_to_session_id: parent.map(str::to_string),
            latest_completion_report: None,
            role: "agent".to_string(),
            joined_at: Instant::now(),
            last_status_change: Instant::now(),
            is_headless: true,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
        },
        event_rx,
    )
}

#[test]
fn swarm_descendants_follow_the_spawn_tree_only() {
    let mut members: HashMap<String, SwarmMember> = HashMap::new();
    for (id, parent) in [
        ("root", None),
        ("a", Some("root")),
        ("b", Some("a")),
        ("c", Some("root")),
        ("other-root", None),
        ("other-child", Some("other-root")),
    ] {
        members.insert(id.to_string(), member(id, parent).0);
    }
    assert_eq!(swarm_descendants(&members, "root"), vec!["a", "b", "c"]);
    assert_eq!(swarm_descendants(&members, "a"), vec!["b"]);
    assert!(swarm_descendants(&members, "b").is_empty());
    // A cycle must not loop or count the session as its own descendant.
    members.insert("x".to_string(), member("x", Some("y")).0);
    members.insert("y".to_string(), member("y", Some("x")).0);
    assert_eq!(swarm_descendants(&members, "x"), vec!["y"]);
}

/// Cancelling a coordinator must stop the running turns of every worker it
/// spawned (and theirs), and leave idle workers and unrelated sessions alone.
#[allow(
    clippy::await_holding_lock,
    reason = "test environment guard serializes process globals across async assertions"
)]
#[tokio::test]
async fn cancelling_a_coordinator_stops_its_running_workers() {
    let tag = format!("cascade-{}", std::process::id());
    let id = |name: &str| format!("{tag}-{name}");
    let mut members: HashMap<String, SwarmMember> = HashMap::new();
    let mut worker_rx = None;
    for (name, parent) in [
        ("coord", None),
        ("worker", Some("coord")),
        ("grandchild", Some("worker")),
        ("idle", Some("coord")),
        ("stranger", None),
    ] {
        let parent = parent.map(id);
        let (member, rx) = member(&id(name), parent.as_deref());
        if name == "worker" {
            worker_rx = Some(rx);
        }
        members.insert(id(name), member);
    }
    let swarm_members = Arc::new(RwLock::new(members));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));

    let worker_signal = InterruptSignal::new();
    let grandchild_signal = InterruptSignal::new();
    let stranger_signal = InterruptSignal::new();
    let _worker_turn =
        crate::turn_cancel_registry::register_active_turn(&id("worker"), worker_signal.clone());
    let _grandchild_turn = crate::turn_cancel_registry::register_active_turn(
        &id("grandchild"),
        grandchild_signal.clone(),
    );
    let _stranger_turn =
        crate::turn_cancel_registry::register_active_turn(&id("stranger"), stranger_signal.clone());

    let stopped = cancel_spawned_descendant_turns(
        &id("coord"),
        &swarm_members,
        &swarms_by_id,
        None,
        None,
        None,
    )
    .await;

    assert_eq!(stopped, vec![id("grandchild"), id("worker")]);
    assert!(worker_signal.is_set(), "spawned worker turn must stop");
    assert!(grandchild_signal.is_set(), "nested worker turn must stop");
    assert!(!stranger_signal.is_set(), "unrelated session untouched");
    let members = swarm_members.read().await;
    assert_eq!(members[&id("worker")].status, "stopped");
    assert_eq!(members[&id("grandchild")].status, "stopped");
    assert_eq!(members[&id("idle")].status, "running", "no turn, no change");
    assert_eq!(members[&id("stranger")].status, "running");
    drop(members);
    let mut worker_rx = worker_rx.expect("worker receiver");
    let mut events = Vec::new();
    while let Ok(event) = worker_rx.try_recv() {
        events.push(event);
    }
    assert!(
        events.iter().any(|event| matches!(
            event,
            ServerEvent::TurnStopped {
                reason: crate::protocol::TurnStopReason::Interrupted,
                ..
            }
        )),
        "an attached worker client is told its turn stopped: {events:?}"
    );
}
