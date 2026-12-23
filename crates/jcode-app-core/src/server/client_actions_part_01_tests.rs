// Purpose: Exercise persisted fork snapshots, working directories and the live empty parent fallback.
// Invariants: Isolate the test home and check that runtime settings and plan state follow the requested parent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_actions_part_01_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_notify.rs
// ├── crates/jcode-app-core/src/server/client_transfer.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/feedback_role_tests.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/instruction_sources.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_stream [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_actions_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_02_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_03_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_04_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_resume_tests.rs
// ├── crates/jcode-app-core/src/server/client_actions_tests.rs
// └── crates/jcode-app-core/src/server/feedback_role_tests.rs
#[path = "feedback_role_tests.rs"]
mod feedback_role_tests;

use super::{
    NotifySessionContext, clone_split_session, create_transfer_child_session, fork_session,
    handle_notify_session, handle_rename_session, handle_resume_all_sessions, handle_set_feature,
    handle_split,
};
use crate::agent::Agent;
use crate::message::{ContentBlock, Message, Role, StreamEvent, ToolDefinition};
use crate::protocol::{FeatureToggle, ServerEvent};
use crate::provider::{EventStream, Provider};
use crate::server::{ClientConnectionInfo, SwarmMember};
use crate::tool::Registry;
use anyhow::Result;
use async_stream::stream;
use async_trait::async_trait;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;
use tokio::sync::{Mutex, RwLock, mpsc};
use tokio::time::{Duration, timeout};

fn unwrap_test_turn_event(mut event: ServerEvent) -> ServerEvent {
    while let ServerEvent::TurnEvent { event: inner, .. } = event {
        event = *inner;
    }
    event
}

#[allow(clippy::type_complexity)]
fn empty_swarm_status_state() -> (
    Arc<RwLock<HashMap<String, std::collections::HashSet<String>>>>,
    Arc<RwLock<std::collections::VecDeque<crate::server::SwarmEvent>>>,
    Arc<std::sync::atomic::AtomicU64>,
    tokio::sync::broadcast::Sender<crate::server::SwarmEvent>,
) {
    let (swarm_event_tx, _) = tokio::sync::broadcast::channel(16);
    (
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(std::collections::VecDeque::new())),
        Arc::new(std::sync::atomic::AtomicU64::new(0)),
        swarm_event_tx,
    )
}

struct MockProvider;

#[derive(Clone, Default)]
struct StreamingMockProvider {
    responses: Arc<StdMutex<VecDeque<Vec<StreamEvent>>>>,
}

impl StreamingMockProvider {
    fn queue_response(&self, events: Vec<StreamEvent>) {
        self.responses.lock().unwrap().push_back(events);
    }
}

#[async_trait]
impl Provider for MockProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Err(anyhow::anyhow!(
            "mock provider complete should not be called in client_actions tests"
        ))
    }

    fn name(&self) -> &str {
        "mock"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(MockProvider)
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
        let events = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_default();
        let stream = stream! {
            for event in events {
                yield Ok(event);
            }
        };
        Ok(Box::pin(stream))
    }

    fn name(&self) -> &str {
        "mock"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn clone_split_session_uses_persisted_session_state() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let mut parent = crate::session::Session::create_with_id(
        "session_parent_split_test".to_string(),
        None,
        None,
    );
    parent.working_dir = Some("/tmp/jcode-split-test".to_string());
    parent.model = Some("gpt-test".to_string());
    parent.system_prompt = Some("forked system prompt".into());
    parent.agent_profile = Some(crate::agent_profile::AgentProfile {
        name: "writer".into(),
        instructions: "saved profile".into(),
        instruction_sources: vec![crate::instruction_sources::InstructionSourceSnapshot {
            id: "file:/snapshot/AGENTS.md".into(),
            kind: crate::instruction_sources::InstructionSourceKind::AgentsMd,
            label: "Project Instructions (AGENTS.md)".into(),
            path: Some("/snapshot/AGENTS.md".into()),
            content: "fork extra snapshot".into(),
            priority: 0,
        }],
    });
    parent.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "hello from parent".to_string(),
            cache_control: None,
        }],
    );
    parent.compaction = Some(
        crate::session::StoredCompactionState {
            summary_text: "summary".to_string(),
            openai_encrypted_content: None,
            covers_up_to_turn: 1,
            original_turn_count: 1,
            compacted_count: 1,
        }
        .into(),
    );
    parent.save().expect("save parent");

    let mut unsaved_parent = parent.clone();
    unsaved_parent.model = Some("unsaved-model".into());
    unsaved_parent.system_prompt = Some("unsaved prompt".into());
    unsaved_parent.agent_profile.as_mut().unwrap().instructions = "unsaved profile".into();
    unsaved_parent.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "unfinished turn".into(),
            cache_control: None,
        }],
    );
    let (child_id, _child_name) =
        clone_split_session(&parent.id, Some(&unsaved_parent)).expect("clone split");
    let child = crate::session::Session::load(&child_id).expect("load child");

    assert_eq!(child.parent_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(child.system_prompt, parent.system_prompt);
    assert_eq!(child.agent_profile, parent.agent_profile);
    assert_eq!(
        child.messages.len(),
        parent.messages.len() + 1,
        "fork should inherit the transcript plus one fork notice"
    );
    assert_eq!(
        child.messages[0].content_preview(),
        parent.messages[0].content_preview()
    );
    let fork_notice = child.messages.last().expect("fork notice message");
    assert_eq!(
        fork_notice.display_role,
        Some(crate::session::StoredDisplayRole::System),
        "fork notice must be hidden from the visible transcript"
    );
    let fork_notice_text = fork_notice.content_preview();
    assert!(
        fork_notice_text.contains("forked") && fork_notice_text.contains(parent.id.as_str()),
        "fork notice should mention the parent session: {fork_notice_text}"
    );
    assert_eq!(child.compaction, parent.compaction);
    assert_eq!(child.working_dir, parent.working_dir);
    assert_eq!(child.model, parent.model);
    assert_eq!(child.status, crate::session::SessionStatus::Closed);
    assert_ne!(child.id, parent.id);

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn fork_session_uses_the_requested_working_directory() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let root = tempfile::tempdir().expect("fork test dirs");
    let parent_dir = root.path().join("parent");
    let child_dir = root.path().join("child");
    std::fs::create_dir_all(&parent_dir).expect("parent dir");
    std::fs::create_dir_all(&child_dir).expect("child dir");
    let mut parent = crate::session::Session::create(None, None);
    parent.working_dir = Some(parent_dir.to_string_lossy().into_owned());
    parent.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "fork me".to_string(),
            cache_control: None,
        }],
    );
    parent.save().expect("save parent");

    let child_working_dir = child_dir.to_string_lossy().into_owned();
    let (child_id, _) = fork_session(&parent.id, Some(&child_working_dir)).expect("fork");
    let child = crate::session::Session::load(&child_id).expect("load child");

    assert_eq!(child.parent_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(
        child.working_dir.as_deref(),
        Some(child_working_dir.as_str())
    );
}

#[test]
fn fork_session_refuses_a_relative_working_directory() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let mut parent = crate::session::Session::create(None, None);
    parent.save().expect("save parent");

    assert!(fork_session(&parent.id, Some("relative/folder")).is_err());
}

#[test]
fn fork_session_copies_runtime_settings_and_plan() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let mut parent = crate::session::Session::create(None, None);
    parent.reasoning_effort = Some("high".into());
    parent.context_cap = Some(123_456);
    parent.subagent_model = Some("subagent-model".into());
    parent.improve_mode = Some(crate::session::SessionImproveMode::RefactorRun);
    parent.autoreview_enabled = Some(true);
    parent.autojudge_enabled = Some(false);
    parent.is_canary = true;
    parent.testing_build = Some("canary-build".into());
    parent.save().expect("save parent");
    crate::todo::save_todos(
        &parent.id,
        &[crate::todo::TodoItem {
            id: "validate".into(),
            content: "Validate the fork".into(),
            status: "pending".into(),
            requires_user_auth: None,
            waiting_reason: Some("waiting on the parent build".into()),
            waiting_on: vec!["parent-build".into()],
            lane_owner: Some(crate::todo::LANE_OWNER_WORKER.into()),
            assigned_to: Some("session_fox".into()),
            ..Default::default()
        }],
    )
    .expect("save parent todos");
    crate::todo::save_plan(
        &parent.id,
        &crate::todo::TodoPlan {
            title: Some("Fork plan".into()),
            user_intention: Some("Keep the plan in the copy".into()),
            ..Default::default()
        },
    )
    .expect("save parent plan");
    crate::todo::save_goals(
        &parent.id,
        &[crate::todo::TodoGoal {
            group: Some("validate".into()),
            feedback_loop: Some("cargo test -p jcode-app-core fork_session".into()),
            ..Default::default()
        }],
    )
    .expect("save parent goals");

    let (child_id, _) = fork_session(&parent.id, None).expect("fork");
    let child = crate::session::Session::load(&child_id).expect("load child");

    assert_eq!(child.reasoning_effort, parent.reasoning_effort);
    assert_eq!(child.context_cap, parent.context_cap);
    assert_eq!(child.subagent_model, parent.subagent_model);
    assert_eq!(child.improve_mode, parent.improve_mode);
    assert_eq!(child.autoreview_enabled, parent.autoreview_enabled);
    assert_eq!(child.autojudge_enabled, parent.autojudge_enabled);
    assert_eq!(child.is_canary, parent.is_canary);
    assert_eq!(child.testing_build, parent.testing_build);
    let (split_id, _) = clone_split_session(&parent.id, None).expect("terminal fork");
    for child_id in [child_id, split_id] {
        let child_todos = crate::todo::load_todos(&child_id).expect("load child todos");
        assert_eq!(child_todos.len(), 1);
        assert!(child_todos[0].waiting_on.is_empty());
        assert!(child_todos[0].waiting_reason.is_none());
        assert!(child_todos[0].assigned_to.is_none());
        let child_plan = crate::todo::load_plan(&child_id).expect("load child plan");
        assert_eq!(child_plan.title.as_deref(), Some("Fork plan"));
        assert_eq!(
            child_plan.user_intention.as_deref(),
            Some("Keep the plan in the copy")
        );
        let child_goals = crate::todo::load_goals(&child_id).expect("load child goals");
        assert_eq!(child_goals.len(), 1);
        assert_eq!(
            child_goals[0].feedback_loop.as_deref(),
            Some("cargo test -p jcode-app-core fork_session")
        );
    }
    assert_eq!(
        crate::todo::load_todos(&parent.id).expect("load parent todos")[0].waiting_on,
        ["parent-build"]
    );
    assert_eq!(
        crate::todo::load_todos(&parent.id).expect("load parent todos")[0].assigned_to,
        Some("session_fox".into())
    );
}

struct SplitTestHome {
    _directory: tempfile::TempDir,
    previous_home: Option<std::ffi::OsString>,
    previous_global_home: Option<std::ffi::OsString>,
}

impl SplitTestHome {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("split test home");
        let previous_home = jcode_env::var_os("JCODE_HOME");
        // Role defaults are written to and read from JCODE_GLOBAL_HOME when set; an
        // inherited value would share them across tests and override client configs.
        let previous_global_home = jcode_env::var_os("JCODE_GLOBAL_HOME");
        crate::env::set_var("JCODE_HOME", directory.path());
        crate::env::remove_var("JCODE_GLOBAL_HOME");
        Self {
            _directory: directory,
            previous_home,
            previous_global_home,
        }
    }
}

impl Drop for SplitTestHome {
    fn drop(&mut self) {
        for (key, value) in [
            ("JCODE_HOME", &self.previous_home),
            ("JCODE_GLOBAL_HOME", &self.previous_global_home),
        ] {
            match value {
                Some(value) => crate::env::set_var(key, value),
                None => crate::env::remove_var(key),
            }
        }
    }
}

async fn new_split_test_agent() -> Arc<Mutex<Agent>> {
    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut session = crate::session::Session::create(None, None);
    session.is_debug = false; // Ordinary empty panel under isolated test mode.
    session.working_dir = Some("/project/empty-split".into());
    session.model = Some(provider.model());
    Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )))
}

fn split_response(
    rx: &mut mpsc::UnboundedReceiver<ServerEvent>,
    request_id: u64,
) -> crate::session::Session {
    let event = rx.try_recv().expect("split must respond");
    let ServerEvent::SplitResponse {
        id,
        new_session_id,
        new_session_name,
    } = event
    else {
        panic!("expected SplitResponse, got {event:?}");
    };
    assert_eq!(id, request_id);
    assert!(!new_session_name.is_empty());
    assert!(rx.try_recv().is_err(), "exactly one split response");
    crate::session::Session::load(&new_session_id).expect("fork must be persisted for attachment")
}

#[tokio::test]
async fn split_empty_live_session_without_persisted_parent() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let agent = new_split_test_agent().await;
    let parent = agent.lock().await.session_for_split().clone();
    assert_eq!(parent.visible_conversation_message_count(), 0);
    assert!(
        !crate::session::session_exists(&parent.id),
        "regression requires an unsaved parent"
    );
    let (tx, mut rx) = mpsc::unbounded_channel();

    handle_split(17, &parent.id, &agent, &tx, None).await;
    let child = split_response(&mut rx, 17);
    assert_ne!(child.id, parent.id);
    assert_eq!(child.parent_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(child.working_dir, parent.working_dir);
    assert_eq!(child.model, parent.model);
    assert_eq!(child.status, crate::session::SessionStatus::Closed);
    assert_eq!(child.messages.len(), parent.messages.len() + 1);
    let notice = child.messages.last().unwrap();
    assert_eq!(
        notice.display_role,
        Some(crate::session::StoredDisplayRole::System)
    );
    assert!(notice.content_preview().contains(&parent.id));
    assert_eq!(agent.lock().await.session_id(), parent.id);
    assert!(
        !crate::session::session_exists(&parent.id),
        "fork must not mutate/persist its parent"
    );
}
