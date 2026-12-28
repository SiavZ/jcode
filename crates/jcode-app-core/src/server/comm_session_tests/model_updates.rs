// Purpose: Update global and per-session worker models and spawn while the coordinator is busy.
// Invariants: Keep global configuration distinct from session overrides and preserve the busy coordinator’s selection.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn global_agent_model_request_updates_server_config_not_session() {
    let _env = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    let agent = test_agent_with_working_dir("routing_global", "/tmp/coord").await;
    let overrides = crate::server::client_actions::set_global_agent_model(
        &agent,
        "routing_global",
        "swarm",
        Some("openai-api:gpt-5.5".into()),
    )
    .await
    .unwrap();
    assert!(
        overrides.is_empty(),
        "a global change must not pin the session"
    );
    assert_eq!(
        crate::config::Config::load().agents.swarm_model.as_deref(),
        Some("openai-api:gpt-5.5")
    );
    crate::server::client_actions::set_global_agent_model(&agent, "routing_global", "swarm", None)
        .await
        .unwrap();
    assert_eq!(crate::config::Config::load().agents.swarm_model, None);
    assert!(
        crate::server::client_actions::set_global_agent_model(
            &agent,
            "routing_global",
            "bogus",
            Some("m".into())
        )
        .await
        .is_err()
    );
    if let Some(previous) = previous {
        crate::env::set_var("JCODE_HOME", previous);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[tokio::test]
async fn session_agent_models_update_and_spawn_while_coordinator_busy() {
    let _env = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    let agent = test_agent_with_working_dir("routing_busy", "/tmp/coord").await;
    let mut session = crate::session::Session::create_with_id("routing_busy".into(), None, None);
    session.model = Some("claude-opus-4-6".into());
    session.provider_key = Some("claude-api".into());
    session.route_api_method = Some("claude-api".into());
    session.save_prepared().unwrap();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([("routing_busy".to_string(), agent.clone())]),
    ));
    let held = agent.lock().await;
    tokio::time::timeout(
        std::time::Duration::from_millis(250),
        crate::server::client_actions::set_session_agent_model(
            &agent,
            "routing_busy",
            "swarm",
            Some("openai-api:gpt-5.5".into()),
        ),
    )
    .await
    .expect("setter must not await busy Agent lock")
    .unwrap();
    let coordinator = resolve_coordinator_spawn_identity("routing_busy", &sessions)
        .await
        .unwrap();
    let configured =
        super::super::session_swarm_model("routing_busy", &sessions, Some("global-model".into()))
            .await;
    let selection = resolve_swarm_spawn_selection(None, configured, &coordinator);
    assert_eq!(selection.model.as_deref(), Some("gpt-5.5"));
    assert_eq!(selection.provider_key.as_deref(), Some("openai-api-key"));
    let provider: Arc<dyn Provider> = Arc::new(RoutingProvider(std::sync::Mutex::new(
        "initial-model".into(),
    )));
    let state = crate::server::SwarmState::new(
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
    );
    let child_id = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        super::super::spawn_swarm_agent(
            "routing_busy",
            "routing-swarm",
            None,
            Some(temp.path().to_string_lossy().into_owned()),
            None,
            Some(crate::config::SwarmSpawnMode::Headless),
            None,
            None,
            Some("routing test".into()),
            None,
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
            &Arc::new(crate::mcp::SharedMcpPool::new(
                crate::mcp::McpConfig::default(),
            )),
            &Arc::new(RwLock::new(HashMap::new())),
            &Arc::new(RwLock::new(HashMap::new())),
        ),
    )
    .await
    .expect("actual spawn must not await coordinator lock")
    .unwrap();
    let child = sessions.read().await.get(&child_id).cloned().unwrap();
    let child = child.lock().await;
    assert_eq!(child.provider_model(), "gpt-5.5");
    assert_eq!(child.session_provider_key().as_deref(), Some("openai-api"));
    drop(child);
    crate::server::client_actions::set_session_agent_model(
        &agent,
        "routing_busy",
        "swarm",
        Some("inherit".into()),
    )
    .await
    .unwrap();
    let configured =
        super::super::session_swarm_model("routing_busy", &sessions, Some("global-model".into()))
            .await;
    let selection = resolve_swarm_spawn_selection(None, configured, &coordinator);
    assert_eq!(selection.model.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(selection.provider_key.as_deref(), Some("claude-api"));
    crate::server::client_actions::set_session_agent_model(&agent, "routing_busy", "swarm", None)
        .await
        .unwrap();
    assert_eq!(
        super::super::session_swarm_model("routing_busy", &sessions, Some("global-model".into()))
            .await
            .as_deref(),
        Some("global-model")
    );
    drop(held);
    if let Some(previous) = previous {
        crate::env::set_var("JCODE_HOME", previous);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}
