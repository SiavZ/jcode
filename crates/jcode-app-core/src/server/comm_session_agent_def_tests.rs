// Purpose: Spawn a named worker and provide isolated definition fixtures for policy and hook checks.
// Invariants: Preserve the persona as the first worker instruction and reject any unexpected inference.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_inherited_policy_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/session_effort.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// └── crates/jcode-app-core/src/server/comm_session_inherited_policy_tests.rs
//! Verify actual swarm spawning preserves persona identity and provides isolated source fixtures.
#![allow(clippy::await_holding_lock)]
use crate::message::{Message, ToolDefinition};
use crate::provider::{EventStream, Provider};
use crate::server::comm_session::spawn_swarm_agent;
use anyhow::Result;
use async_trait::async_trait;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use tokio::sync::{RwLock, broadcast};

#[derive(Default)]
struct QuietProvider {
    model: std::sync::Mutex<String>,
    effort: std::sync::Mutex<Option<String>>,
}

#[async_trait]
impl Provider for QuietProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        anyhow::bail!("agent definition spawn test must not make model calls")
    }
    fn name(&self) -> &str {
        "mock"
    }
    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }
    fn set_model(&self, model: &str) -> Result<()> {
        *self.model.lock().unwrap() = model
            .rsplit_once(':')
            .map(|(_, model)| model)
            .unwrap_or(model)
            .to_string();
        Ok(())
    }
    fn reasoning_effort(&self) -> Option<String> {
        self.effort.lock().unwrap().clone()
    }
    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        *self.effort.lock().unwrap() = Some(effort.to_string());
        Ok(())
    }
    fn available_efforts(&self) -> Vec<&'static str> {
        vec!["none", "minimal", "low", "medium", "high", "xhigh", "max"]
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            model: std::sync::Mutex::new(self.model()),
            effort: std::sync::Mutex::new(self.reasoning_effort()),
        })
    }
}

#[tokio::test]
async fn spawn_with_agent_delivers_persona_first_and_sets_agent_type() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let project = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(project.path().join(".git")).unwrap();
    std::fs::create_dir_all(project.path().join(".claude/agents")).unwrap();
    std::fs::write(
        project.path().join(".claude/agents/reviewer.md"),
        "---\nname: reviewer\ndescription: Reviews code\n---\nYou are a strict reviewer.\n",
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
    register_coordinator(&state, project.path());
    let mcp = Arc::new(crate::mcp::SharedMcpPool::new(
        crate::mcp::McpConfig::default(),
    ));
    let cwd = project.path().to_string_lossy().into_owned();
    let spawn = |agent: Option<&str>| {
        let agent = agent.map(str::to_string);
        let cwd = cwd.clone();
        let (sessions, provider, state, mcp) = (&sessions, &provider, &state, &mcp);
        async move {
            spawn_swarm_agent(
                "coord",
                "agent-def-swarm",
                None,
                Some(cwd),
                None,
                Some(crate::config::SwarmSpawnMode::Headless),
                None,
                None,
                Some("review".into()),
                agent,
                sessions,
                &Arc::new(RwLock::new(String::new())),
                provider,
                &state.members,
                &state.swarms_by_id,
                &state.coordinators,
                &state.plans,
                &Arc::new(RwLock::new(VecDeque::new())),
                &Arc::new(AtomicU64::new(0)),
                &broadcast::channel(16).0,
                mcp,
                &Arc::new(RwLock::new(HashMap::new())),
                &Arc::new(RwLock::new(HashMap::new())),
            )
            .await
        }
    };

    let unknown = spawn(Some("nobody")).await.unwrap_err().to_string();
    let child_id = spawn(Some("reviewer")).await.unwrap();
    let plain_id = spawn(None).await.unwrap();

    let child = sessions.read().await.get(&child_id).cloned().unwrap();
    let (persona_index, first_persona, total) = {
        let child = child.lock().await;
        let texts: Vec<String> = child
            .messages()
            .iter()
            .map(|message| {
                message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        crate::message::ContentBlock::Text { text, .. } => Some(text.clone()),
                        _ => None,
                    })
                    .collect::<String>()
            })
            .collect();
        let index = texts
            .iter()
            .position(|text| text.contains("# Agent persona: reviewer"));
        let personas = texts
            .iter()
            .filter(|t| t.contains("# Agent persona"))
            .count();
        (
            index,
            texts.get(index.unwrap_or(0)).cloned().unwrap_or_default(),
            (texts.len(), personas),
        )
    };
    let first = first_persona;
    let identity = crate::hooks::swarm_identity(&child_id);
    let plain_identity = crate::hooks::swarm_identity(&plain_id);
    let plain = sessions.read().await.get(&plain_id).cloned().unwrap();
    let plain_has_persona = plain
        .lock()
        .await
        .messages()
        .iter()
        .any(|m| format!("{:?}", m.content).contains("Agent persona"));
    crate::hooks::forget_swarm_identity(&child_id);
    crate::hooks::forget_swarm_identity(&plain_id);
    match previous {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }

    assert!(unknown.contains("Available: reviewer"), "{unknown}");
    let persona_index = persona_index.expect("persona message present");
    assert!(
        persona_index <= 1,
        "persona must open the transcript, found at {persona_index}"
    );
    assert_eq!(total.1, 1, "persona delivered exactly once");
    assert!(first.contains("# Agent persona: reviewer"), "{first}");
    assert!(first.contains("You are a strict reviewer."));
    assert_eq!(identity.unwrap().agent_type.as_deref(), Some("reviewer"));
    assert_eq!(plain_identity.unwrap().agent_type, None);
    assert!(!plain_has_persona);
}

struct PolicyFx {
    sessions: crate::server::SessionAgents,
    provider: Arc<dyn Provider>,
    state: crate::server::SwarmState,
    mcp: Arc<crate::mcp::SharedMcpPool>,
    cwd: String,
}

impl PolicyFx {
    fn new(cwd: String) -> Self {
        let state = crate::server::SwarmState::new(
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        );
        register_coordinator(&state, std::path::Path::new(&cwd));
        Self {
            sessions: Arc::new(crate::server::session_manager::SessionManager::from_agents(
                HashMap::new(),
            )),
            provider: Arc::new(QuietProvider::default()),
            state,
            mcp: Arc::new(crate::mcp::SharedMcpPool::new(
                crate::mcp::McpConfig::default(),
            )),
            cwd,
        }
    }

    async fn spawn(&self, agent: &str) -> String {
        let headless = crate::config::SwarmSpawnMode::Headless;
        self.try_spawn(Some(agent), headless, None).await.unwrap()
    }

    async fn try_spawn(
        &self,
        agent: Option<&str>,
        mode: crate::config::SwarmSpawnMode,
        model: Option<&str>,
    ) -> Result<String> {
        spawn_swarm_agent(
            "coord",
            "policy-swarm",
            None,
            Some(self.cwd.clone()),
            None,
            Some(mode),
            model.map(str::to_string),
            None,
            Some("policy".into()),
            agent.map(str::to_string),
            &self.sessions,
            &Arc::new(RwLock::new(String::new())),
            &self.provider,
            &self.state.members,
            &self.state.swarms_by_id,
            &self.state.coordinators,
            &self.state.plans,
            &Arc::new(RwLock::new(VecDeque::new())),
            &Arc::new(AtomicU64::new(0)),
            &broadcast::channel(16).0,
            &self.mcp,
            &Arc::new(RwLock::new(HashMap::new())),
            &Arc::new(RwLock::new(HashMap::new())),
        )
        .await
    }

    async fn worker_state(&self, id: &str) -> (String, Option<String>, Vec<String>) {
        let agent = self.sessions.read().await.get(id).cloned().unwrap();
        let agent = agent.lock().await;
        let mut tools = agent.tool_names().await;
        tools.sort();
        (
            agent.provider_model(),
            crate::session_effort::session_effort(id),
            tools,
        )
    }
}

fn write_definition(project: &std::path::Path, dir: &str, text: &str) {
    let path = project.join(dir).join("policy-agent.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn register_coordinator(state: &crate::server::SwarmState, cwd: &std::path::Path) {
    let (tx, _) = tokio::sync::mpsc::unbounded_channel();
    state.members.try_write().unwrap().insert(
        "coord".into(),
        crate::server::SwarmMember {
            session_id: "coord".into(),
            event_tx: tx,
            event_txs: HashMap::new(),
            working_dir: Some(cwd.to_owned()),
            swarm_id: Some("agent-def-swarm".into()),
            swarm_enabled: true,
            status: "ready".into(),
            detail: None,
            friendly_name: Some("coord".into()),
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: "coordinator".into(),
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
}

#[path = "comm_session_agent_hook_tests.rs"]
mod hook_cases;
#[path = "comm_session_agent_policy_tests.rs"]
mod policy_cases;

#[path = "comm_session_inherited_policy_tests.rs"]
mod inherited_policy_cases;

#[test]
fn native_fork_preserves_a_literal_provider_prefix() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = QuietProvider::default();
    *provider.model.lock().unwrap() = "mock:future-777".into();
    let mut child = crate::session::Session::create(None, None);
    child.provider_key = Some("mock".into());
    child.model = Some(provider.model());
    child.restore_gateway(&provider).unwrap();
    assert_eq!(provider.model(), "mock:future-777");
}

#[tokio::test]
async fn implicit_worker_preserves_parent_cli_default() {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let fx = PolicyFx::new(home.root().to_string_lossy().into_owned());
    fx.provider.set_model("test-model").unwrap();
    let parent = crate::agent::Agent::new(fx.provider.clone(), crate::tool::Registry::empty());
    fx.sessions
        .write_for_test()
        .await
        .insert("coord".into(), Arc::new(tokio::sync::Mutex::new(parent)));
    use crate::config::SwarmSpawnMode::{Headless, Inline};
    for mode in [Headless, Inline] {
        let id = fx.try_spawn(None, mode, None).await.unwrap();
        let (_, effort, _) = fx.worker_state(&id).await;
        crate::hooks::forget_swarm_identity(&id);
        assert_eq!(effort.as_deref(), None);
    }
}
