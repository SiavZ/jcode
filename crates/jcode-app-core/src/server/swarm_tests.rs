// Purpose: Build reusable member fixtures and check ancestry, worker counts, expiry and redacted labels.
// Invariants: Count only working children of the root, stop traversal on cycles and keep credentials out of previews.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm/departure.rs
// ├── crates/jcode-app-core/src/server/swarm/inline.rs
// ├── crates/jcode-app-core/src/server/swarm/plans.rs
// ├── crates/jcode-app-core/src/server/swarm/progress.rs
// ├── crates/jcode-app-core/src/server/swarm/retention.rs
// ├── crates/jcode-app-core/src/server/swarm/status_broadcast.rs
// ├── crates/jcode-app-core/src/server/swarm_hook_identity_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/broadcasts.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/departure.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/fanout.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/session/streaming.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_hook_identity_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/salvage.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/broadcasts.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/departure.rs
// └── crates/jcode-app-core/src/server/swarm_tests/fanout.rs
use super::{
    broadcast_swarm_plan, broadcast_swarm_plan_with_previous, broadcast_swarm_status,
    broadcast_swarm_status_now, member_in_status_broadcast, member_status_is_dead,
    monitor_wait_status, now_unix_ms, parse_swarm_tasks, refresh_swarm_task_staleness,
    remove_session_from_swarm, salvage_assignments_of_dead_member, swarm_ancestors,
    swarm_is_self_or_ancestor, swarm_spawn_depth, touch_swarm_task_progress, update_member_status,
    update_member_status_with_report,
};
use crate::plan::PlanItem;
use crate::protocol::{NotificationType, ServerEvent};
use crate::server::{SwarmMember, VersionedPlan};
use jcode_swarm_core::{summarize_plan_items, truncate_detail};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{RwLock, mpsc};

#[test]
fn inline_worker_environment_is_removed_when_its_scope_ends() {
    let parent = "inline-env-cleanup-parent";
    let child = "inline-env-cleanup-child";
    let env = HashMap::from([("INLINE_WORKER_SECRET".into(), "test-only".into())]);
    crate::session_env::set_session_env(parent, env.clone()).unwrap();
    {
        crate::session_env::inherit_session_env(parent, child);
        let _guard = super::inline::InlineWorkerEnv(child.into());
        assert_eq!(crate::session_env::session_env(child), env);
    }
    assert!(crate::session_env::session_env(child).is_empty());
    assert_eq!(crate::session_env::session_env(parent), env);
    crate::session_env::remove_session_env(parent);
}

fn plan_item(id: &str, content: &str) -> PlanItem {
    PlanItem {
        content: content.to_string(),
        status: "pending".to_string(),
        priority: "medium".to_string(),
        id: id.to_string(),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
    }
}

#[test]
fn truncate_detail_collapses_whitespace_and_ellipsizes() {
    assert_eq!(truncate_detail("hello   there\nworld", 11), "hello th...");
}

#[test]
fn summarize_plan_items_limits_output() {
    let items = vec![
        plan_item("1", "inspect"),
        plan_item("2", "refactor"),
        plan_item("3", "test"),
    ];

    assert_eq!(
        summarize_plan_items(&items, 2),
        "inspect; refactor (+1 more)"
    );
}

#[test]
fn parse_swarm_tasks_accepts_wrapped_json() {
    let text = "Plan:\n[{\"description\":\"A\",\"prompt\":\"B\",\"subagent_type\":\"general\"}]";
    let tasks = parse_swarm_tasks(text);

    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].description, "A");
    assert_eq!(tasks[0].prompt, "B");
    assert_eq!(tasks[0].subagent_type.as_deref(), Some("general"));
}

fn swarm_member(
    session_id: &str,
    role: &str,
    is_headless: bool,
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
            status: "ready".to_string(),
            detail: None,
            task_label: None,
            friendly_name: Some(session_id.to_string()),
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: role.to_string(),
            joined_at: Instant::now(),
            last_status_change: Instant::now(),
            is_headless,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
        },
        event_rx,
    )
}

#[test]
fn swarm_parallelism_counts_only_the_roots_working_children() {
    let mut members = HashMap::new();
    for (id, owner, status) in [
        ("root", None, "running"),
        ("other", None, "running"),
        ("foreign", Some("other"), "running"),
        ("finished", Some("root"), "completed"),
        ("idle", Some("root"), "ready"),
        ("visible", Some("root"), "running"),
        ("headless", Some("root"), "thinking"),
    ] {
        let (mut member, _) = swarm_member(id, "agent", id == "headless");
        member.report_back_to_session_id = owner.map(str::to_owned);
        member.status = status.into();
        members.insert(id.to_owned(), member);
    }
    use super::super::state::active_workers_for_root as count;
    assert_eq!(count(&members, "root"), Some(2));
    assert_eq!(count(&members, "other"), Some(1));
    assert_eq!(count(&members, "visible"), None);
    assert_eq!(count(&members, "headless"), None);
    assert_eq!(count(&members, "missing"), None);
    members.get_mut("headless").unwrap().status = "stopped".into();
    members.get_mut("visible").unwrap().swarm_id = Some("unrelated".into());
    assert_eq!(count(&members, "root"), Some(0));
    members.get_mut("root").unwrap().swarm_enabled = false;
    assert_eq!(count(&members, "root"), None);
}

#[test]
fn swarm_parallelism_standalone_counts_live_markers_not_stale_status() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let root = crate::id::new_id("root");
    let id = super::super::util::swarm_id_for_session(&root).unwrap();
    let (mut worker, _) = swarm_member("parallelism-probe", "agent", true);
    worker.swarm_id = Some(id.clone());
    worker.report_back_to_session_id = Some(root.clone());
    worker.status = "running".into();
    super::super::swarm_persistence::persist_swarm_state(&id, None, Some(&root), &[worker]);
    let marker = crate::session::StreamingGuard::new("parallelism-probe");
    assert_eq!(super::super::standalone_active_workers(&root), Some(1));
    drop(marker);
    assert_eq!(super::super::standalone_active_workers(&root), Some(0));
}

fn member_with_parent(session_id: &str, parent: Option<&str>) -> SwarmMember {
    let (mut member, _rx) = swarm_member(session_id, "agent", false);
    member.report_back_to_session_id = parent.map(str::to_string);
    member
}

#[test]
fn idle_spawned_worker_reap_selects_only_finished_idle_spawned_agents() {
    use super::idle_spawned_worker_reap_candidates;

    let idle_after = Duration::from_secs(60);
    let old = Instant::now() - Duration::from_secs(120);

    // Finished spawned worker, idle past the window: reapable.
    let mut reapable = member_with_parent("reapable", Some("coord"));
    reapable.status = "ready".to_string();
    reapable.last_status_change = old;

    // Terminal-status spawned worker: reapable.
    let mut stopped = member_with_parent("stopped", Some("coord"));
    stopped.status = "completed".to_string();
    stopped.last_status_change = old;

    // Same shape but user-created (no spawner): never reaped.
    let mut user_owned = member_with_parent("user-owned", None);
    user_owned.status = "ready".to_string();
    user_owned.last_status_change = old;

    // Spawned but still running: not reaped.
    let mut running = member_with_parent("running", Some("coord"));
    running.status = "running".to_string();
    running.last_status_change = old;

    // Spawned and finished, but recently: not reaped yet.
    let mut fresh = member_with_parent("fresh", Some("coord"));
    fresh.status = "ready".to_string();

    // Spawned coordinator (sub-swarm manager): never reaped by role.
    let mut sub_coordinator = member_with_parent("sub-coord", Some("coord"));
    sub_coordinator.role = "coordinator".to_string();
    sub_coordinator.status = "ready".to_string();
    sub_coordinator.last_status_change = old;

    let members: HashMap<String, SwarmMember> = [
        reapable,
        stopped,
        user_owned,
        running,
        fresh,
        sub_coordinator,
    ]
    .into_iter()
    .map(|member| (member.session_id.clone(), member))
    .collect();

    let mut candidates = idle_spawned_worker_reap_candidates(&members, idle_after);
    candidates.sort();
    assert_eq!(
        candidates,
        vec!["reapable".to_string(), "stopped".to_string()]
    );
}

#[test]
fn idle_worker_reap_window_env_zero_disables() {
    // Note: mutating the process env in tests is racy in general, but this
    // env var is read on every call (not cached), and no other test touches
    // it.
    jcode_env::set_var("JCODE_SWARM_IDLE_WORKER_REAP_SECS", "0");
    assert_eq!(super::swarm_idle_worker_reap_after(), None);
    jcode_env::set_var("JCODE_SWARM_IDLE_WORKER_REAP_SECS", "90");
    assert_eq!(
        super::swarm_idle_worker_reap_after(),
        Some(Duration::from_secs(90))
    );
    jcode_env::remove_var("JCODE_SWARM_IDLE_WORKER_REAP_SECS");
    assert!(super::swarm_idle_worker_reap_after().is_some());
}

#[test]
fn status_broadcast_keeps_live_and_recently_terminal_members_only() {
    let retention = Duration::from_secs(900);

    let (live, _rx) = swarm_member("live", "agent", false);
    assert!(member_in_status_broadcast(&live, retention));

    let (mut fresh_terminal, _rx) = swarm_member("fresh", "agent", false);
    fresh_terminal.status = "completed".to_string();
    assert!(member_in_status_broadcast(&fresh_terminal, retention));

    let (mut stale_terminal, _rx) = swarm_member("stale", "agent", false);
    stale_terminal.status = "stopped".to_string();
    stale_terminal.last_status_change = Instant::now() - Duration::from_secs(901);
    assert!(!member_in_status_broadcast(&stale_terminal, retention));

    // A stale *live* status is never filtered, no matter how old.
    let (mut old_live, _rx) = swarm_member("old-live", "agent", false);
    old_live.last_status_change = Instant::now() - Duration::from_secs(100_000);
    assert!(member_in_status_broadcast(&old_live, retention));
}

#[test]
fn swarm_depth_and_ancestry_follow_report_back_chain() {
    let mut members: HashMap<String, SwarmMember> = HashMap::new();
    for (id, parent) in [
        ("root", None),
        ("a", Some("root")),
        ("b", Some("a")),
        ("c", Some("b")),
    ] {
        members.insert(id.to_string(), member_with_parent(id, parent));
    }

    assert_eq!(swarm_spawn_depth(&members, "root"), 0);
    assert_eq!(swarm_spawn_depth(&members, "a"), 1);
    assert_eq!(swarm_spawn_depth(&members, "c"), 3);
    assert_eq!(swarm_ancestors(&members, "c"), vec!["b", "a", "root"]);

    // Ownership: an ancestor (or self) owns the subtree.
    assert!(swarm_is_self_or_ancestor(&members, "a", "c"));
    assert!(swarm_is_self_or_ancestor(&members, "root", "c"));
    assert!(swarm_is_self_or_ancestor(&members, "c", "c"));
    // A sibling/descendant is not an ancestor.
    assert!(!swarm_is_self_or_ancestor(&members, "c", "a"));
    assert!(!swarm_is_self_or_ancestor(&members, "b", "a"));
}

#[test]
fn swarm_ancestry_guards_against_cycles() {
    let mut members: HashMap<String, SwarmMember> = HashMap::new();
    // x -> y -> x is a (pathological) cycle; depth must terminate.
    members.insert("x".to_string(), member_with_parent("x", Some("y")));
    members.insert("y".to_string(), member_with_parent("y", Some("x")));
    assert_eq!(swarm_spawn_depth(&members, "x"), 1);
    assert_eq!(swarm_ancestors(&members, "x"), vec!["y"]);
}

#[path = "swarm_owner_tests.rs"]
mod owner_notifications;

#[test]
fn swarm_detail_preview_redacts_a_credential_at_the_start_of_a_request() {
    // Reported from the field: `swarm status` echoed the coordinator's task
    // preview, which copied the head of a user message that began with a
    // deliberately supplied credential.
    let request = "DEPLOY_TOKEN=tok_live_4f9a8b7c6d5e use this to roll the staging cluster, then verify the rollout and report back with the pod status";
    let preview = super::truncate_detail(request, 120);
    assert!(!preview.contains("tok_live_4f9a8b7c6d5e"), "{preview}");
    assert!(
        preview.starts_with("DEPLOY_TOKEN=[REDACTED_SECRET] use this"),
        "{preview}"
    );
    assert!(preview.chars().count() <= 120);

    // A token cut off by the preview limit must not survive as a prefix.
    let cut = super::truncate_detail(
        &format!(
            "{} sk-ant-oat01-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",
            "x".repeat(96)
        ),
        120,
    );
    assert!(!cut.contains("sk-ant-oat01"), "{cut}");

    // Huge prompts are only scanned at the head, and ordinary text is unchanged.
    let big = format!("refactor the parser {}", "y ".repeat(200_000));
    assert!(super::truncate_detail(&big, 30).starts_with("refactor the parser"));
    assert_eq!(
        super::truncate_detail("hello   there\nworld", 11),
        "hello th..."
    );
}

#[tokio::test]
async fn swarm_task_label_redacts_credentials() {
    let members = Arc::new(tokio::sync::RwLock::new(HashMap::new()));
    let (member, _rx) = swarm_member("worker", "agent", false);
    members.write().await.insert("worker".to_string(), member);
    super::set_member_task_label("worker", "API_KEY=abcd1234efgh fix the build", &members).await;
    let label = members.read().await["worker"].task_label.clone().unwrap();
    assert!(!label.contains("abcd1234efgh"), "{label}");
    assert!(label.contains("fix the build"), "{label}");
}

#[path = "swarm_hook_identity_tests.rs"]
mod hook_identity;

#[path = "swarm_tests/broadcasts.rs"]
mod broadcasts;
#[path = "swarm_tests/departure.rs"]
mod departure;
#[path = "swarm_tests/fanout.rs"]
mod fanout;
