// Purpose: Compare assistant picker and numeric rewind boundaries, repair and undo behavior.
// Invariants: Commit one durable undo slot and preserve it on rejected or ineffective rewinds.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/rewind.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/checkpoint_input.rs
// ├── crates/jcode-app-core/src/agent_tests/rewind/recovery.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent_tests/rewind.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/checkpoint_input.rs
// └── crates/jcode-app-core/src/agent_tests/rewind/recovery.rs
use super::*;

#[path = "checkpoint_input.rs"]
mod checkpoint_input;

struct AssistantRewindHome {
    _dir: tempfile::TempDir,
    previous: Option<std::ffi::OsString>,
}

impl AssistantRewindHome {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", dir.path());
        crate::config::Config::invalidate_cache();
        Self {
            _dir: dir,
            previous,
        }
    }
}

impl Drop for AssistantRewindHome {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(home) => crate::env::set_var("JCODE_HOME", home),
            None => crate::env::remove_var("JCODE_HOME"),
        }
        crate::config::Config::invalidate_cache();
    }
}

fn rewind_text(value: &str) -> ContentBlock {
    ContentBlock::Text {
        text: value.into(),
        cache_control: None,
    }
}

fn rewind_message_ids(agent: &Agent) -> Vec<String> {
    agent
        .session
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect()
}

#[tokio::test]
async fn assistant_picker_and_numeric_rewind_share_prefix_and_one_durable_undo_slot() {
    let _env = crate::storage::lock_test_env();
    let _home = AssistantRewindHome::new();
    let mut agent = Agent::new(Arc::new(BoundSavedAccountProvider), Registry::empty());
    let mut answers = Vec::new();
    for index in 0..3 {
        agent.add_message(Role::User, vec![rewind_text(&format!("prompt {index}"))]);
        answers.push(agent.add_message(
            Role::Assistant,
            vec![rewind_text(&format!("answer {index}"))],
        ));
    }
    agent.session.save().unwrap();
    let original = rewind_message_ids(&agent);
    let first_boundary = agent.session.rewind_stored_len_for_message(2).unwrap();
    assert_eq!(agent.rewind_to_message(2).unwrap(), 4);
    assert_eq!(rewind_message_ids(&agent), original[..first_boundary]);
    assert_eq!(agent.undo_rewind().unwrap(), 4);
    assert_eq!(rewind_message_ids(&agent), original);
    assert!(agent.undo_rewind().is_err());
    let second_boundary = agent.session.rewind_stored_len_for_message(4).unwrap();
    let result = agent
        .rewind_checkpoint(
            &format!("assistant:{}", answers[1]),
            jcode_session_types::RewindMode::ConversationOnly,
        )
        .await
        .unwrap();
    assert_eq!(
        result.target_kind,
        jcode_session_types::RewindTargetKind::AssistantMessage
    );
    assert!(result.prompt.is_empty());
    assert!(result.images.is_empty());
    assert_eq!(rewind_message_ids(&agent), original[..second_boundary]);
    assert!(agent.rewind_undo_snapshot.is_some());
    assert_eq!(agent.undo_rewind().unwrap(), 2);
    assert_eq!(rewind_message_ids(&agent), original);
    assert!(agent.provider_session_id.is_none());
    assert!(agent.session.provider_session_id.is_none());
    assert!(agent.provider_conversation_reset_pending);
    assert_eq!(
        Session::load(agent.session_id())
            .unwrap()
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        original
    );
    assert_eq!(agent.rewind_to_message(5).unwrap(), 1);
    assert_eq!(
        agent.session.rewind_target_count(),
        5,
        "new numeric target after undo is recomputed"
    );
    assert_eq!(agent.undo_rewind().unwrap(), 1);
    assert_eq!(rewind_message_ids(&agent), original);
}

#[tokio::test]
async fn assistant_reset_failure_preserves_committed_prefix_and_transcript_undo() {
    let _env = crate::storage::lock_test_env();
    let _home = AssistantRewindHome::new();
    let mut agent = Agent::new(Arc::new(FailingConversationReset), Registry::empty());
    agent.add_message(Role::User, vec![rewind_text("prompt")]);
    let answer = agent.add_message(Role::Assistant, vec![rewind_text("kept")]);
    let retained = rewind_message_ids(&agent);
    agent.add_message(Role::User, vec![rewind_text("removed future")]);
    let original = rewind_message_ids(&agent);
    agent.session.save().unwrap();
    let error = agent
        .rewind_checkpoint(
            &format!("assistant:{answer}"),
            jcode_session_types::RewindMode::ConversationOnly,
        )
        .await
        .unwrap_err();
    assert!(error.contains("reset unavailable"));
    assert_eq!(rewind_message_ids(&agent), retained);
    assert!(agent.provider_conversation_reset_pending);
    assert!(agent.rewind_undo_snapshot.is_some());
    assert!(
        agent
            .run_turn(false)
            .await
            .unwrap_err()
            .to_string()
            .contains("reset unavailable")
    );
    agent.undo_rewind().unwrap();
    assert_eq!(rewind_message_ids(&agent), original);
    assert!(agent.provider_conversation_reset_pending);
    assert!(agent.rewind_undo_snapshot.is_none());
}

#[tokio::test]
async fn assistant_mixed_tool_boundary_uses_existing_missing_result_repair_once() {
    let _env = crate::storage::lock_test_env();
    let _home = AssistantRewindHome::new();
    let mut agent = Agent::new(Arc::new(BoundSavedAccountProvider), Registry::empty());
    agent.add_message(Role::User, vec![rewind_text("prompt")]);
    let answer = agent.add_message(
        Role::Assistant,
        vec![
            rewind_text("visible text before a tool"),
            ContentBlock::ToolUse {
                id: "rewind-paired-call".into(),
                name: "read".into(),
                input: serde_json::json!({}),
                thought_signature: None,
            },
        ],
    );
    let prefix = rewind_message_ids(&agent);
    agent.add_message(
        Role::User,
        vec![ContentBlock::ToolResult {
            tool_use_id: "rewind-paired-call".into(),
            content: "old result".into(),
            is_error: None,
        }],
    );
    agent.add_message(Role::Assistant, vec![rewind_text("final answer")]);
    agent.session.save().unwrap();
    agent
        .rewind_checkpoint(
            &format!("assistant:{answer}"),
            jcode_session_types::RewindMode::ConversationOnly,
        )
        .await
        .unwrap();
    assert_eq!(
        rewind_message_ids(&agent),
        prefix,
        "rewind keeps the exact legacy stored prefix"
    );
    assert_eq!(agent.repair_missing_tool_outputs(), 1);
    assert_eq!(agent.repair_missing_tool_outputs(), 0);
    let results: Vec<_> = agent
        .session
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::ToolResult {
                tool_use_id,
                is_error,
                content,
            } if tool_use_id == "rewind-paired-call" => Some((is_error, content)),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 1);
    assert_eq!(*results[0].0, Some(true));
    assert_eq!(results[0].1, TOOL_OUTPUT_MISSING_TEXT);
}

#[tokio::test]
async fn assistant_noop_and_file_mode_refusal_do_not_replace_existing_undo() {
    let _env = crate::storage::lock_test_env();
    let _home = AssistantRewindHome::new();
    let mut agent = Agent::new(Arc::new(BoundSavedAccountProvider), Registry::empty());
    agent.add_message(Role::User, vec![rewind_text("prompt")]);
    let answer = agent.add_message(Role::Assistant, vec![rewind_text("answer")]);
    agent.add_message(Role::User, vec![rewind_text("future")]);
    agent.session.save().unwrap();
    agent.rewind_to_message(2).unwrap();
    let snapshot_ids = agent
        .rewind_undo_snapshot
        .as_ref()
        .unwrap()
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect::<Vec<_>>();
    let result = agent
        .rewind_checkpoint(
            &format!("assistant:{answer}"),
            jcode_session_types::RewindMode::ConversationOnly,
        )
        .await
        .unwrap();
    assert_eq!(result.removed_messages, 0);
    for mode in [
        jcode_session_types::RewindMode::FilesOnly,
        jcode_session_types::RewindMode::ConversationAndFiles,
    ] {
        assert!(
            agent
                .rewind_checkpoint(&format!("assistant:{answer}"), mode)
                .await
                .is_err()
        );
    }
    assert_eq!(
        agent
            .rewind_undo_snapshot
            .as_ref()
            .unwrap()
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        snapshot_ids
    );
}

struct FailingConversationReset;

#[async_trait]
impl Provider for FailingConversationReset {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        panic!("a failed reset must block provider continuation")
    }
    async fn reset_conversation_state(&self) -> Result<()> {
        anyhow::bail!("reset unavailable")
    }
    fn name(&self) -> &str {
        "reset-test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

#[path = "rewind/recovery.rs"]
mod recovery;
