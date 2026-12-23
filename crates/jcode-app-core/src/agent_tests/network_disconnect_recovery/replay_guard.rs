// Purpose: Exercise relay and completed-tool failures and compaction limits across stream reopenings.
// Invariants: Preserve completed rounds and prevent retries from replaying side effects or replenishing the compaction budget.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/replay_guard.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn streamed_errors_cannot_replay_a_relay_or_a_completed_tool() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        for relay in [false, true] {
            for message in [
                "connection reset by peer",
                "context_length_exceeded: prompt is too long",
            ] {
                let mut events = vec![];
                if !relay {
                    events.push(StreamEvent::ToolResult {
                        tool_use_id: "already-ran".into(),
                        content: "ok".into(),
                        is_error: false,
                    });
                }
                events.push(StreamEvent::Error {
                    message: message.into(),
                    retry_after_secs: None,
                });
                let mut provider =
                    ScriptedNetworkProvider::new(vec![MockCallScript::Events(events)]);
                provider.relay = relay;
                let calls = provider.calls.clone();
                let mut agent = Agent::new(Arc::new(provider), Registry::empty());
                for _ in 0..20 {
                    agent.add_message(Role::User, Message::user("old").content);
                    agent.add_message(Role::Assistant, Message::user("reply").content);
                }
                let error = run_script(&mut agent, streaming).await.unwrap_err();
                assert!(format!("{error:#}").contains(message));
                assert_eq!(*calls.lock().unwrap(), 1);
                assert!(agent.session.compaction.is_none());
                if !relay {
                    assert_eq!(
                        crate::network_retry::hosted_turn_stop(&error.to_string()),
                        Some(crate::network_retry::HostedTurnStop::CommittedWork)
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn relay_keeps_completed_tool_round_across_rollback_or_terminal_error() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        for failed in [false, true] {
            let mut events = vec![
                StreamEvent::TextDelta("checked once".into()),
                StreamEvent::ToolUseStart {
                    id: "unique".into(),
                    name: "read".into(),
                },
                StreamEvent::ToolInputDelta("{}".into()),
                StreamEvent::ToolUseEnd,
                StreamEvent::ToolResult {
                    tool_use_id: "unique".into(),
                    content: "stored".into(),
                    is_error: false,
                },
            ];
            if failed {
                events.push(StreamEvent::Error {
                    message: "hosted turn not replayable: 429".into(),
                    retry_after_secs: Some(1),
                });
            } else {
                events.extend([
                    StreamEvent::TextDelta("discard".into()),
                    StreamEvent::RetryRollback { attempt: 2, max: 3 },
                    StreamEvent::TextDelta("clean answer".into()),
                    StreamEvent::MessageEnd {
                        stop_reason: Some("end_turn".into()),
                    },
                ]);
            }
            let mut provider = ScriptedNetworkProvider::new(vec![MockCallScript::Events(events)]);
            provider.relay = true;
            let mut agent = Agent::new(Arc::new(provider), Registry::empty());
            assert_eq!(run_script(&mut agent, streaming).await.is_err(), failed);
            let blocks: Vec<_> = agent
                .session
                .messages
                .iter()
                .flat_map(|m| &m.content)
                .collect();
            assert_eq!(
                blocks
                    .iter()
                    .filter(|b| matches!(b,ContentBlock::ToolUse{id,..} if id=="unique"))
                    .count(),
                1
            );
            assert_eq!(blocks.iter().filter(|b| matches!(b,ContentBlock::ToolResult{tool_use_id,content,..} if tool_use_id=="unique" && content=="stored")).count(), 1);
            assert!(
                !blocks
                    .iter()
                    .any(|b| matches!(b,ContentBlock::Text{text,..} if text.contains("discard")))
            );
            assert_eq!(
                blocks
                    .iter()
                    .any(|b| matches!(b,ContentBlock::Text{text,..} if text=="clean answer")),
                !failed
            );
        }
    }
}

#[tokio::test]
async fn opening_another_stream_does_not_reset_the_compaction_budget() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        let provider = ScriptedNetworkProvider::new(vec![
            MockCallScript::StreamEventError {
                message: "context_length_exceeded: prompt is too long".into()
            };
            12
        ]);
        let calls = provider.calls.clone();
        let mut agent = Agent::new(Arc::new(provider), Registry::empty());
        for _ in 0..256 {
            agent.add_message(Role::User, Message::user("older context").content);
            agent.add_message(Role::Assistant, Message::user("previous response").content);
        }
        run_script(&mut agent, streaming).await.unwrap_err();
        let count = *calls.lock().unwrap();
        assert!(
            (2..=Agent::MAX_CONTEXT_LIMIT_RETRIES as usize + 1).contains(&count),
            "requests: {count}"
        );
    }
}
