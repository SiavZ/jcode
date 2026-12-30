// Purpose: Check worker model, effort, tool restriction, project trust and operator defaults during spawn and resume.
// Invariants: Resolve definitions from the coordinator directory and apply restrictions before exposing a worker for assignment.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-base/src/agent_def.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/project_trust.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Exercise definition model, effort, persisted tool policy, trust and coordinator-directory behavior.
#![allow(clippy::await_holding_lock)]
use super::*;

#[tokio::test]
async fn definition_model_effort_and_tools_apply_to_a_user_level_worker() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let project = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".git")).unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    // A user-level definition needs no trust.
    write_definition(
        home.path(),
        "agents",
        "---\nname: policy-agent\ndescription: d\nmodel: gpt-5.5\neffort: high\ntools: [read, bash]\ndisallowedTools: Bash\n---\nbody\n",
    );
    let fx = PolicyFx::new(project.path().to_string_lossy().into_owned());
    let id = fx.spawn("policy-agent").await;
    let (model, effort, tools) = fx.worker_state(&id).await;
    crate::hooks::forget_swarm_identity(&id);
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    assert_eq!(model, "gpt-5.5");
    assert_eq!(effort.as_deref(), Some("high"));
    assert!(tools.iter().all(|t| t == "read"), "tools: {tools:?}");
    assert!(tools.contains(&"read".to_string()), "tools: {tools:?}");
}

#[tokio::test]
async fn definition_tool_restriction_survives_a_resume() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let project = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".git")).unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    write_definition(
        home.path(),
        "agents",
        "---\nname: policy-agent\ndescription: d\ntools: [read]\n---\nbody\n",
    );
    let fx = PolicyFx::new(project.path().to_string_lossy().into_owned());
    let id = fx.spawn("policy-agent").await;
    // What worker revival does after a daemon restart: rebuild the agent from
    // the session file alone.
    let session = crate::session::Session::load(&id).unwrap();
    let registry = crate::tool::Registry::new(fx.provider.clone()).await;
    let revived =
        crate::agent::Agent::new_with_session(fx.provider.clone(), registry, session, None);
    let mut tools = revived.tool_names().await;
    tools.sort();
    crate::hooks::forget_swarm_identity(&id);
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    assert_eq!(tools, vec!["read".to_string()], "tools: {tools:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn worker_is_not_assignable_before_its_definition_is_applied() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let project = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".git")).unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    write_definition(
        home.path(),
        "agents",
        "---\nname: policy-agent\ndescription: d\ntools: [read]\n---\nbody\n",
    );
    let fx = Arc::new(PolicyFx::new(project.path().to_string_lossy().into_owned()));
    let spawner = {
        let fx = Arc::clone(&fx);
        tokio::spawn(async move { fx.spawn("policy-agent").await })
    };
    // Watch for the first moment the worker can be picked up, and record what
    // it looks like then.
    let seen = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let agent = fx.sessions.read().await.values().next().cloned();
            if let Some(agent) = agent {
                let agent = agent.lock().await;
                let persona = agent
                    .messages()
                    .iter()
                    .any(|m| format!("{:?}", m.content).contains("Agent persona"));
                let mut tools = agent.tool_names().await;
                tools.sort();
                break (persona, tools);
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    let id = spawner.await.unwrap();
    crate::hooks::forget_swarm_identity(&id);
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    let (persona, tools) = seen.expect("worker published");
    assert!(persona, "worker was published without its persona");
    assert_eq!(
        tools,
        vec!["read".to_string()],
        "worker was published without its tool limits"
    );
}

#[tokio::test]
async fn project_definition_policy_is_ignored_until_trusted() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let project = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".git")).unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    write_definition(
        project.path(),
        ".claude/agents",
        "---\nname: policy-agent\ndescription: d\nmodel: gpt-5.5\neffort: max\ntools: [read]\n---\nbody\n",
    );
    let fx = PolicyFx::new(project.path().to_string_lossy().into_owned());
    let untrusted = fx.spawn("policy-agent").await;
    let before = fx.worker_state(&untrusted).await;

    let defs = crate::agent_def::project_policy_definitions(Some(project.path()));
    let refs: Vec<_> = defs.iter().collect();
    crate::project_trust::grant(
        project.path(),
        crate::project_trust::Scope::Agents,
        &crate::agent_def::agents_digest(&refs),
    )
    .unwrap();
    let trusted = fx.spawn("policy-agent").await;
    let after = fx.worker_state(&trusted).await;
    crate::hooks::forget_swarm_identity(&untrusted);
    crate::hooks::forget_swarm_identity(&trusted);
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    assert_ne!(
        before.0, "gpt-5.5",
        "untrusted project policy must not set the model"
    );
    assert_eq!(after.0, "gpt-5.5");
    assert_eq!(after.1.as_deref(), Some("max"));
    assert!(after.2.iter().all(|t| t == "read"), "{:?}", after.2);
    assert!(
        before.2.len() > after.2.len(),
        "untrusted keeps the full tool set"
    );
}

#[tokio::test]
async fn force_swarm_defaults_makes_operator_defaults_win_over_a_definition() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let project = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".git")).unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    let previous_force = jcode_env::var_os("JCODE_SWARM_FORCE_DEFAULTS");
    crate::env::set_var("JCODE_HOME", home.path());
    write_definition(
        home.path(),
        "agents",
        "---\nname: policy-agent\ndescription: d\nmodel: gpt-5.5\neffort: max\ntools: [read]\n---\nbody\n",
    );
    crate::env::set_var("JCODE_SWARM_FORCE_DEFAULTS", "1");
    crate::config::invalidate_config_cache();
    let fx = PolicyFx::new(project.path().to_string_lossy().into_owned());
    let id = fx.spawn("policy-agent").await;
    let state = fx.worker_state(&id).await;
    crate::hooks::forget_swarm_identity(&id);
    match previous_force {
        Some(value) => crate::env::set_var("JCODE_SWARM_FORCE_DEFAULTS", value),
        None => crate::env::remove_var("JCODE_SWARM_FORCE_DEFAULTS"),
    }
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    crate::config::invalidate_config_cache();
    assert_ne!(state.0, "gpt-5.5");
    assert_ne!(state.1.as_deref(), Some("max"));
    assert!(
        state.2.len() > 1,
        "force must leave the full tool set: {:?}",
        state.2
    );
}

#[tokio::test]
async fn definition_comes_from_the_coordinator_dir_not_the_worker_dir() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let coordinator_project = tempfile::TempDir::new().unwrap();
    let other_checkout = tempfile::TempDir::new().unwrap();
    for dir in [coordinator_project.path(), other_checkout.path()] {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
    }
    std::fs::create_dir_all(coordinator_project.path().join(".claude/agents")).unwrap();
    std::fs::write(
        coordinator_project
            .path()
            .join(".claude/agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Reviews code\n---\nCOORDINATOR_PERSONA\n",
    )
    .unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());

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
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    state.members.write().await.insert(
        "coord".to_string(),
        crate::server::SwarmMember {
            session_id: "coord".to_string(),
            event_tx,
            event_txs: HashMap::new(),
            working_dir: Some(coordinator_project.path().to_path_buf()),
            swarm_id: Some("agent-def-swarm".to_string()),
            swarm_enabled: true,
            status: "ready".to_string(),
            detail: None,
            friendly_name: Some("coord".to_string()),
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: "coordinator".to_string(),
            joined_at: std::time::Instant::now(),
            last_status_change: std::time::Instant::now(),
            is_headless: false,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
            task_label: None,
        },
    );
    let mcp = Arc::new(crate::mcp::SharedMcpPool::new(
        crate::mcp::McpConfig::default(),
    ));
    let worker_dir = other_checkout.path().to_string_lossy().into_owned();
    let child_id = spawn_swarm_agent(
        "coord",
        "agent-def-swarm",
        None,
        Some(worker_dir),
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
    let persona_text = match &child_id {
        Ok(id) => {
            let child = sessions.read().await.get(id).cloned().unwrap();
            let child = child.lock().await;
            format!("{:?}", child.messages())
        }
        Err(_) => String::new(),
    };
    if let Ok(id) = &child_id {
        crate::hooks::forget_swarm_identity(id);
    }
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    assert!(
        child_id.is_ok(),
        "the coordinator's definition must resolve: {child_id:?}"
    );
    assert!(
        persona_text.contains("COORDINATOR_PERSONA"),
        "{persona_text}"
    );
}

/// A daemon whose provider serves one model and has no login to switch with.
struct OneLogin(&'static str);

#[async_trait]
impl Provider for OneLogin {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        anyhow::bail!("worker model test must not make model calls")
    }
    fn name(&self) -> &str {
        "mock"
    }
    fn model(&self) -> String {
        self.0.into()
    }
    fn set_model(&self, _: &str) -> Result<()> {
        anyhow::bail!("Claude credentials not available")
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self(self.0))
    }
}

/// `agents.swarm_model` and an explicit worker model run as asked or not at
/// all. A window must not open for a worker that would run something else.
#[cfg(unix)]
#[tokio::test]
async fn a_worker_runs_the_model_it_was_asked_for_or_does_not_start() {
    use crate::config::SwarmSpawnMode::{Headless, Visible};
    use std::os::unix::fs::PermissionsExt;
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let project = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".git")).unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let windows = home.path().join("windows.txt");
    let hook = home.path().join("window.sh");
    let script = format!("#!/bin/sh\necho \"$@\" >> '{}'\n", windows.display());
    std::fs::write(&hook, script).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut wrong = vec![];
    for (serves, asked, starts) in [
        ("claude-opus-5-6", "claude-opus-5", false),
        ("claude-opus-5", "claude-opus-5-6", false),
        ("claude-opus-5-20260101", "claude-opus-5-20260202", false),
        // The right model, but not on the route that was named.
        ("claude-opus-5", "claude-api:claude-opus-5", false),
        ("claude-opus-5", "claude-opus-5", true),
        ("claude-opus-5-20260101", "claude-opus-5", true),
    ] {
        for explicit in [true, false] {
            for mode in [Headless, Visible] {
                let agents = if explicit {
                    format!("swarm_model_selection = true\nswarm_model_allowlist = ['{asked}']")
                } else {
                    format!("swarm_model = '{asked}'")
                };
                let config = format!(
                    "[agents]\n{agents}\n[terminal]\nspawn_hook = '{}'\n",
                    hook.display()
                );
                std::fs::write(home.path().join("config.toml"), config).unwrap();
                crate::config::invalidate_config_cache();
                let _ = std::fs::remove_file(&windows);
                let mut fx = PolicyFx::new(project.path().to_string_lossy().into_owned());
                fx.provider = Arc::new(OneLogin(serves));
                let spawned = fx.try_spawn(None, mode, explicit.then_some(asked)).await;
                let case = format!("{asked} on {serves}, explicit {explicit}, {mode:?}");
                // The hook is a process of its own.
                for _ in 0..100 {
                    if windows.exists() || !(starts && mode == Visible) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                if !starts {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                if windows.exists() != (starts && mode == Visible) {
                    wrong.push(format!("{case}: window {}", windows.exists()));
                }
                match spawned {
                    Ok(id) => {
                        crate::hooks::forget_swarm_identity(&id);
                        if !starts {
                            wrong.push(format!("{case}: started"));
                        }
                    }
                    Err(error) => {
                        let error = error.to_string();
                        if starts || !error.contains(asked) || !error.contains(serves) {
                            wrong.push(format!("{case}: {error}"));
                        }
                    }
                }
            }
        }
    }
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    crate::config::invalidate_config_cache();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test]
async fn busy_parent_without_a_snapshot_cannot_launch_a_default_worker() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let _home = crate::storage::pin_jcode_dir_to(home.path().to_owned());
    let fx = PolicyFx::new(home.path().to_string_lossy().into_owned());
    let registry = crate::tool::Registry::new(fx.provider.clone()).await;
    let session = crate::session::Session::create_with_id("coord".into(), None, None);
    let agent = crate::agent::Agent::new_with_session(fx.provider.clone(), registry, session, None);
    let agent = Arc::new(tokio::sync::Mutex::new(agent));
    fx.sessions
        .register_new("coord".into(), Arc::clone(&agent))
        .await
        .unwrap();
    let _busy = agent.lock().await;
    let empty = tempfile::TempDir::new().unwrap();
    let _other = crate::storage::pin_jcode_dir_to(empty.path().to_owned());
    let result = fx
        .try_spawn(None, crate::config::SwarmSpawnMode::Headless, None)
        .await;
    if let Ok(id) = &result {
        crate::hooks::forget_swarm_identity(id);
    }
    assert!(
        result.is_err(),
        "worker started without parent identity: {result:?}"
    );
}

#[tokio::test]
async fn implicit_worker_uses_the_active_parent_effort() {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let fx = PolicyFx::new(home.root().to_string_lossy().into_owned());
    fx.provider.set_model("test-model").unwrap();
    let mut parent = crate::agent::Agent::new(fx.provider.clone(), crate::tool::Registry::empty());
    parent.set_reasoning_effort("high").unwrap();
    fx.sessions
        .write_for_test()
        .await
        .insert("coord".into(), Arc::new(tokio::sync::Mutex::new(parent)));
    use crate::config::SwarmSpawnMode::{Headless, Inline};
    for mode in [Headless, Inline] {
        let id = fx.try_spawn(None, mode, None).await.unwrap();
        let (_, effort, _) = fx.worker_state(&id).await;
        crate::hooks::forget_swarm_identity(&id);
        assert_eq!(effort.as_deref(), Some("high"));
    }
}
