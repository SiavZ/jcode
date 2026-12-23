// Purpose: Check live usage projection, rewind accounting and missing token reports in both agent loops.
// Invariants: Keep lifetime output through rewind and distinguish accepted missing observations from rejected tool streams.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/usage_history.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn live_status_capture_merges_native_fragments_before_projecting() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let report = |input_tokens, output_tokens, cache_read_input_tokens| StreamEvent::TokenUsage {
        input_tokens,
        output_tokens,
        cache_read_input_tokens,
        cache_creation_input_tokens: None,
    };
    let provider = ScriptedNetworkProvider::new(vec![MockCallScript::Events(vec![
        StreamEvent::InputIncludesCache(false),
        report(Some(20), None, Some(100)),
        report(None, Some(3), None),
        report(Some(0), Some(0), None),
        report(Some(10), Some(1), Some(0)),
        StreamEvent::TextDelta("answer".into()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".into()),
        },
    ])]);
    let mut agent = Agent::new(Arc::new(provider), Registry::empty());
    let capture = crate::server::CaptureStatus::new();
    agent
        .run_once_capture_observed("prompt", None, Some(&capture))
        .await?;
    let status = capture.snapshot();
    assert_eq!(
        (status.input_tokens, status.output_tokens),
        (Some(120), Some(3))
    );
    Ok(())
}

#[tokio::test]
async fn receipt_history_rewind_drops_context_not_lifetime_output() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let provider = ScriptedNetworkProvider::new(vec![MockCallScript::Events(vec![
        StreamEvent::TokenUsage {
            input_tokens: Some(20),
            output_tokens: Some(2),
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
        },
        StreamEvent::TextDelta("answer".into()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".into()),
        },
    ])]);
    let mut agent = Agent::new(Arc::new(provider), Registry::empty());
    let text = agent
        .run_once_capture_with_attachments("prompt", vec![])
        .await?;
    assert_eq!(text.trim(), "answer");
    let id = agent.session_id().to_string();
    assert_eq!(
        crate::session_metrics::snapshot(&id, std::time::Duration::from_secs(60))
            .unwrap()
            .turns,
        1
    );
    assert_eq!(
        crate::session_metrics::token_totals(&id),
        (Some(20), Some(2))
    );
    assert!(agent.rewind_to_message(0).is_err());
    assert!(crate::session_telemetry::load_context(&agent.session).is_some());
    let compaction = agent.registry.compaction();
    compaction.write().await.update_observed_input_tokens(9_999);
    {
        let lock = compaction.read().await;
        assert!(agent.rewind_to_message(1).is_err());
        assert_eq!(lock.stats().observed_input_tokens, Some(9_999));
        assert!(crate::session_telemetry::load_context(&agent.session).is_some());
    }
    assert_eq!(agent.rewind_to_message(1).unwrap(), 1);
    assert_eq!(compaction.read().await.stats().observed_input_tokens, None);
    assert!(crate::session_telemetry::load_context(&agent.session).is_none());
    assert_eq!(crate::session_metrics::token_totals(&id), (None, Some(2)));
    crate::session_telemetry::save_context(&agent.session, 9, None, "mock-network", None, None);
    {
        let mut lock = compaction.write().await;
        lock.update_observed_input_tokens(9);
        assert!(agent.undo_rewind().is_err());
        assert!(crate::session_telemetry::load_context(&agent.session).is_some());
    }
    assert_eq!(agent.undo_rewind().unwrap(), 1);
    assert_eq!(compaction.read().await.stats().observed_input_tokens, None);
    assert!(crate::session_telemetry::load_context(&agent.session).is_none());
    assert_eq!(agent.session.token_usage_totals().output_tokens, 2);
    Ok(())
}

#[tokio::test]
async fn both_agent_loops_forget_stale_compaction_input_on_accepted_missing_prompt() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for streaming in [false, true] {
        for input in [None, Some(0)] {
            let provider = ScriptedNetworkProvider::new(vec![MockCallScript::Events(vec![
                StreamEvent::TokenUsage {
                    input_tokens: input,
                    output_tokens: Some(10),
                    cache_read_input_tokens: None,
                    cache_creation_input_tokens: None,
                },
                StreamEvent::TextDelta("answer".into()),
                StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".into()),
                },
            ])]);
            let mut agent = Agent::new(Arc::new(provider), Registry::empty());
            let compaction = agent.registry.compaction();
            compaction.write().await.update_observed_input_tokens(9_999);
            if streaming {
                agent.add_message(Role::User, Message::user("check").content);
                let (tx, _rx) = tokio_mpsc::unbounded_channel();
                agent.run_turn_streaming_mpsc(tx).await?;
            } else {
                agent
                    .run_once_capture_with_attachments("check", vec![])
                    .await?;
            }
            assert_eq!(compaction.read().await.stats().observed_input_tokens, input);
            assert_eq!(
                crate::session_telemetry::load_context(&agent.session).map(|v| v.context_tokens),
                input
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn both_agent_loops_keep_previous_observation_on_rejected_tool_stream() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for streaming in [false, true] {
        let provider = ScriptedNetworkProvider::new(vec![MockCallScript::Events(vec![
            StreamEvent::TokenUsage {
                input_tokens: Some(1234),
                output_tokens: Some(1),
                cache_read_input_tokens: None,
                cache_creation_input_tokens: None,
            },
            StreamEvent::ToolUseStart {
                id: "x".into(),
                name: "read".into(),
            },
            StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            },
        ])]);
        // The fork syncs the request route on every exit, so keep the model fixed.
        *provider.calls.lock().unwrap() = 1;
        let mut agent = Agent::new(Arc::new(provider), Registry::empty());
        let compaction = agent.registry.compaction();
        compaction.write().await.update_observed_input_tokens(999);
        crate::session_telemetry::save_context(
            &agent.session,
            999,
            None,
            "mock-network",
            None,
            None,
        );
        assert!(run_script(&mut agent, streaming).await.is_err());
        assert_eq!(
            compaction.read().await.stats().observed_input_tokens,
            Some(999)
        );
        assert_eq!(
            crate::session_telemetry::load_context(&agent.session)
                .unwrap()
                .context_tokens,
            999
        );
    }
    Ok(())
}

#[tokio::test]
async fn both_agent_loops_keep_omitted_response_history_incomplete() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    for streaming in [false, true] {
        let end = StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".into()),
        };
        let counters = StreamEvent::TokenUsage {
            input_tokens: Some(20),
            output_tokens: Some(1),
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
        };
        let omitted = if streaming {
            vec![end.clone()]
        } else {
            vec![
                StreamEvent::TextDelta(" \t ".into()),
                counters.clone(),
                end.clone(),
            ]
        };
        let provider = ScriptedNetworkProvider::new(vec![
            MockCallScript::Events(omitted),
            MockCallScript::Events(vec![
                StreamEvent::TextDelta("recovered".into()),
                counters,
                StreamEvent::MeteredCost(Some(7)),
                end,
            ]),
        ]);
        let calls = provider.calls.clone();
        let mut agent = Agent::new(Arc::new(provider), Registry::empty());
        agent.add_message(Role::User, Message::user("check").content);
        agent.add_message_ext(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: "call".into(),
                name: "read".into(),
                input: serde_json::json!({}),
                thought_signature: None,
            }],
            None,
            Some(serde_json::from_value(serde_json::json!({
                "input_tokens": 10, "output_tokens": 1, "metered_cost_nanos": 3
            }))?),
        );
        agent.add_message(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "call".into(),
                content: "ok".into(),
                is_error: None,
            }],
        );
        if streaming {
            let (tx, _rx) = tokio_mpsc::unbounded_channel();
            agent.run_turn_streaming_mpsc(tx).await?;
        } else {
            agent.run_turn(false).await?;
        }
        assert_eq!(*calls.lock().unwrap(), 2);
        let restored = Session::load(agent.session_id())?;
        let receipts: Vec<_> = restored
            .messages
            .iter()
            .filter(|msg| msg.role == Role::Assistant)
            .map(|msg| {
                msg.token_usage
                    .as_ref()
                    .and_then(|u| u.response_cost_nanos())
            })
            .collect();
        assert_eq!(receipts, [Some(3), Some(7)]);
        let totals = restored.token_usage_totals();
        assert!(totals.partial);
        assert_eq!(totals.complete_cost_nanos(), None);
        assert!(
            crate::session::render_messages(&restored)
                .iter()
                .all(|row| row.response_stats.is_none())
        );
    }
    Ok(())
}
