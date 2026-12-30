// Purpose: Record hook output at headless session start and running worker stop.
// Invariants: Check immutable worker identity on both transitions and restore hook configuration.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Verify session_start and stopped-worker hooks observe the immutable worker identity.
#![allow(clippy::await_holding_lock)]
use super::*;

/// Point `event_env` at a script that appends `$JCODE_HOOK_*` fields to a
/// record file, returning the file. Callers restore the variable with
/// [`unset_recording_hook`].
#[cfg(unix)]
fn set_recording_hook(
    dir: &std::path::Path,
    event_env: &str,
    body: &str,
) -> (std::path::PathBuf, Option<std::ffi::OsString>) {
    use std::os::unix::fs::PermissionsExt;
    let record = dir.join(format!("{event_env}.txt"));
    let script = dir.join(format!("{event_env}.sh"));
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' \"{body}\" >> {}\n",
            crate::terminal_launch::sh_escape(&record.to_string_lossy())
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let previous = jcode_env::var_os(event_env);
    crate::env::set_var(event_env, script.to_string_lossy().to_string());
    let event = event_env
        .trim_start_matches("JCODE_HOOK_")
        .to_ascii_lowercase();
    wait_for_hook_config(&event, true);
    (record, previous)
}

#[cfg(unix)]
fn unset_recording_hook(event_env: &str, previous: Option<std::ffi::OsString>) {
    match previous {
        Some(value) => crate::env::set_var(event_env, value),
        None => crate::env::remove_var(event_env),
    }
    let event = event_env
        .trim_start_matches("JCODE_HOOK_")
        .to_ascii_lowercase();
    wait_for_hook_config(&event, false);
}

/// The hook config cache re-checks the environment on a throttle.
#[cfg(unix)]
fn wait_for_hook_config(event: &str, configured: bool) {
    for _ in 0..200 {
        if crate::hooks::hook_configured(event) == configured {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

#[cfg(unix)]
fn read_record(record: &std::path::Path, session: &str) -> String {
    // The hook configuration is process-wide. Other agents can fire it first.
    let prefix = format!("{session}|");
    for _ in 0..100 {
        if let Ok(data) = std::fs::read_to_string(record)
            && let Some(line) = data.lines().find(|line| line.starts_with(&prefix))
        {
            return line.to_owned();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    String::new()
}

#[cfg(unix)]
#[tokio::test]
async fn headless_session_start_hook_sees_worker_identity() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let project = tempfile::TempDir::new().unwrap();
    let hooks_dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".git")).unwrap();
    std::fs::create_dir_all(project.path().join(".claude/agents")).unwrap();
    std::fs::write(
        project.path().join(".claude/agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Reviews code\n---\nBe strict.\n",
    )
    .unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let (record, previous_hook) = set_recording_hook(
        hooks_dir.path(),
        "JCODE_HOOK_SESSION_START",
        "$JCODE_HOOK_SESSION_ID|$JCODE_HOOK_AGENT_TYPE|$JCODE_HOOK_SWARM_ID|$JCODE_HOOK_COORDINATOR_SESSION_ID",
    );

    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let provider: Arc<dyn Provider> = Arc::new(QuietProvider::default());
    let state = crate::server::SwarmState::new(
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
    );
    register_coordinator(&state, project.path());
    let mcp = Arc::new(crate::mcp::SharedMcpPool::new(
        crate::mcp::McpConfig::default(),
    ));
    let child_id = spawn_swarm_agent(
        "coord",
        "start-hook-swarm",
        None,
        Some(project.path().to_string_lossy().into_owned()),
        None,
        Some(crate::config::SwarmSpawnMode::Headless),
        None,
        None,
        Some("review".into()),
        Some("reviewer".into()),
        &sessions,
        &Arc::new(RwLock::new(String::new())),
        &provider,
        &state.members,
        &state.swarms_by_id,
        &state.coordinators,
        &state.plans,
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &broadcast::channel(16).0,
        &mcp,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(HashMap::new())),
    )
    .await;
    let child_id = child_id.unwrap();
    let recorded = read_record(&record, &child_id);
    unset_recording_hook("JCODE_HOOK_SESSION_START", previous_hook);
    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    crate::hooks::forget_swarm_identity(&child_id);
    assert_eq!(
        recorded,
        format!("{child_id}|reviewer|start-hook-swarm|coord")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn stopping_a_running_worker_fires_swarm_member_end() {
    let _env = crate::storage::lock_test_env();
    // The stop request persists its final response under the runtime dir for
    // 30s and replays it for an identical request. Without a private dir a
    // rerun inside that window replays instead of stopping, and no hook fires.
    let runtime_dir = tempfile::TempDir::new().unwrap();
    let previous_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime_dir.path());
    let hooks_dir = tempfile::TempDir::new().unwrap();
    let coord_dir = tempfile::TempDir::new().unwrap();
    let state = crate::server::SwarmState::new(
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
    );
    let member = |id: &str, role: &str, status: &str, dir: Option<&std::path::Path>| {
        let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
        crate::server::SwarmMember {
            session_id: id.to_string(),
            event_tx,
            event_txs: HashMap::new(),
            working_dir: dir.map(std::path::Path::to_path_buf),
            swarm_id: Some("stop-hook-swarm".to_string()),
            swarm_enabled: true,
            status: status.to_string(),
            detail: None,
            friendly_name: Some(id.to_string()),
            report_back_to_session_id: (role == "agent").then(|| "coord".to_string()),
            latest_completion_report: None,
            role: role.to_string(),
            joined_at: std::time::Instant::now(),
            last_status_change: std::time::Instant::now(),
            is_headless: true,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
            task_label: None,
        }
    };
    {
        let mut members = state.members.write().await;
        members.insert(
            "coord".into(),
            member("coord", "coordinator", "ready", Some(coord_dir.path())),
        );
        members.insert(
            "stop-hook-worker".into(),
            member("stop-hook-worker", "agent", "running", None),
        );
    }
    crate::hooks::register_swarm_identity(
        "stop-hook-worker",
        crate::hooks::SwarmIdentity {
            swarm_id: "stop-hook-swarm".into(),
            coordinator_session_id: "coord".into(),
            parent_session_id: "coord".into(),
            label: Some("task".into()),
            agent_type: Some("reviewer".into()),
        },
    );
    let (record, previous_hook) = set_recording_hook(
        hooks_dir.path(),
        "JCODE_HOOK_SWARM_MEMBER_END",
        "$JCODE_HOOK_AGENT_ID|$JCODE_HOOK_STATUS|$JCODE_HOOK_AGENT_TYPE|$(pwd -P)",
    );

    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let (client_tx, _client_rx) = tokio::sync::mpsc::unbounded_channel();
    let subscriptions = Arc::new(RwLock::new(HashMap::new()));
    let by_session = Arc::new(RwLock::new(HashMap::new()));
    let interrupts = Arc::new(RwLock::new(HashMap::new()));
    crate::server::comm_session::handle_comm_stop(
        1,
        "coord".to_string(),
        "stop-hook-worker".to_string(),
        false,
        &client_tx,
        &sessions,
        &state.members,
        &state.swarms_by_id,
        &state.coordinators,
        &state.plans,
        &subscriptions,
        &by_session,
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &broadcast::channel(16).0,
        &interrupts,
        &crate::server::SwarmMutationRuntime::default(),
    )
    .await;
    let recorded = read_record(&record, "stop-hook-worker");
    unset_recording_hook("JCODE_HOOK_SWARM_MEMBER_END", previous_hook);
    match previous_runtime {
        Some(value) => crate::env::set_var("JCODE_RUNTIME_DIR", value),
        None => crate::env::remove_var("JCODE_RUNTIME_DIR"),
    }
    crate::hooks::forget_swarm_identity("stop-hook-worker");
    let expected_dir = std::fs::canonicalize(coord_dir.path()).unwrap();
    assert_eq!(
        recorded,
        format!(
            "stop-hook-worker|stopped|reviewer|{}",
            expected_dir.display()
        ),
        "{recorded}"
    );
}
