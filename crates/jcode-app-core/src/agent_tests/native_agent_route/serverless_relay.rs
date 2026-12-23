// Purpose: Check relay forwarding of history, inline HTML authorization, usage checkpoints and manual compaction.
// Invariants: Do not run a second remote turn on rejection or inject local MCP announcements into relay history.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/native_agent_route/serverless_relay.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/session_commands/mod.rs
// ├── crates/jcode-app-core/src/tool/inline_html.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn serverless_relay_forwards_only_an_authorized_inline_html_marker() {
    use crate::tool::inline_html::{ISSUER, NAME};
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        let provider = Arc::new(ServerlessRelayProvider::default());
        let registry = Registry::empty();
        register_fake_deferred_mcp_surface(&registry).await;
        let mut agent = Agent::new(provider.clone(), registry);
        let sid = agent.session.id.clone();
        for (issuer, disabled, expected) in [
            (None, false, false),
            (Some(sid.clone()), false, true),
            (None, false, false),
            (Some("different-session".into()), false, false),
            (Some(sid.clone()), true, false),
        ] {
            if disabled {
                agent.disabled_tools.insert(NAME.to_owned());
            }
            provider.expected_preview.store(expected, Ordering::SeqCst);
            agent.add_message(Role::User, user_text("latest task"));
            ISSUER
                .scope(issuer, async {
                    if streaming {
                        let (tx, _rx) = tokio_mpsc::unbounded_channel();
                        agent.run_turn_streaming_mpsc(tx).await.unwrap();
                    } else {
                        agent.run_turn(false).await.unwrap();
                    }
                })
                .await;
        }
        assert_eq!(provider.requests.lock().unwrap().len(), 5);
    }
}

#[tokio::test]
async fn serverless_relay_checkpoints_usage_and_rejections_without_replay() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        // Ordinary preflight, critical preflight, then a real rejection below budget.
        for (usage, emergency) in [(Some(919_103), false), (Some(960_000), true), (None, true)] {
            let overflow = usage.is_none();
            let provider = Arc::new(ServerlessRelayProvider {
                overflow,
                ..Default::default()
            });
            let mut agent = Agent::new(provider.clone(), Registry::empty());
            for _ in 0..20 {
                agent.add_message(Role::User, user_text("prior user"));
                agent.add_message(Role::Assistant, user_text("prior reply"));
            }
            agent.add_message(Role::User, user_text("latest task"));
            let before = agent.session.messages.len();
            if let Some(usage) = usage {
                agent
                    .registry
                    .compaction()
                    .write()
                    .await
                    .set_budget(1_000_000);
                agent.update_compaction_usage_from_stream(Some(usage)).await;
            }
            let result = if streaming {
                let (tx, _rx) = tokio_mpsc::unbounded_channel();
                agent.run_turn_streaming_mpsc(tx).await
            } else {
                agent.run_turn(false).await.map(|_| ())
            };
            assert_eq!(result.is_err(), overflow);
            let requests = provider.requests.lock().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].0.len() < before, !overflow);
            let summary = &agent.session.compaction.as_ref().unwrap().summary_text;
            assert_eq!(
                summary.contains("Emergency compaction"),
                emergency,
                "{summary}"
            );
            assert_eq!(summary.contains("provider rejected"), overflow, "{summary}");
            assert_eq!(summary.contains("context overflow"), overflow, "{summary}");
            if !overflow {
                assert!(
                    matches!(&requests[0].0[0].content[0], ContentBlock::Text { text, .. } if text.contains(summary))
                );
            }
            if !emergency {
                assert!(summary.contains("earlier messages"), "{summary}");
                assert!(summary.contains("full transcript"), "{summary}");
            }
            assert!(agent.session.messages.len() >= before);
            agent.add_message(Role::User, user_text("continue"));
            assert!(agent.native_agent_messages().len() < before);
        }
    }
}

#[tokio::test]
async fn serverless_relay_manual_compaction_does_not_execute_another_turn() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Arc::new(ServerlessRelayProvider::default());
    let mut agent = Agent::new(provider.clone(), Registry::empty());
    for _ in 0..20 {
        agent.add_message(Role::User, user_text("prior user"));
        agent.add_message(Role::Assistant, user_text("prior reply"));
    }
    let before = agent.session.messages.len();
    let trusted = crate::session_commands::test_compact_context();
    assert!(agent.request_manual_compaction(None, &trusted).1);
    assert!(provider.requests.lock().unwrap().is_empty());
    assert_eq!(agent.session.messages.len(), before);
    let checkpoint = agent.session.compaction.clone().unwrap();
    let summary = &checkpoint.summary_text;
    assert!(!summary.contains("Emergency compaction"), "{summary}");
    assert!(!summary.contains("provider rejected"), "{summary}");
    assert!(!summary.contains("context overflow"), "{summary}");
    assert!(summary.contains("Manual checkpoint"), "{summary}");
    agent.add_message(Role::User, user_text("resume now"));
    let messages = agent.native_agent_messages();
    assert!(messages.len() < before);
    assert!(
        matches!(&messages[0].content[0], ContentBlock::Text { text, .. } if text.contains(summary))
    );
    assert!(
        matches!(&messages.last().unwrap().content[0], ContentBlock::Text {text, ..} if text == "resume now")
    );
}

#[tokio::test]
async fn serverless_relay_does_not_announce_local_mcp_tools() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let registry = Registry::empty();
    register_fake_deferred_mcp_surface(&registry).await;
    registry
        .register(
            "mcp__local__private".into(),
            Arc::new(FakeMcpTool {
                name: "private".into(),
            }),
        )
        .await;
    let mut agent = Agent::new(Arc::new(ServerlessRelayProvider::default()), registry);
    let initial_messages = agent.session.messages.len();
    for mode in [
        crate::config::McpToolsMode::Auto,
        crate::config::McpToolsMode::OnDemand,
    ] {
        agent.mcp_tools_mode = mode;
        agent.announce_late_mcp_tools().await;
        assert!(agent.announced_mcp_tools.is_empty());
        assert_eq!(agent.session.messages.len(), initial_messages);
    }
}

#[tokio::test]
async fn serverless_relay_outer_agent_forwards_native_history_and_saved_system() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for streaming in [false, true] {
        let provider = Arc::new(ServerlessRelayProvider::default());
        let mut agent = Agent::new(provider.clone(), Registry::empty());
        agent.set_system_prompt("saved relay system override");
        let original: Vec<Message> = serde_json::from_value(serde_json::json!([
            {"role":"user", "content":[{"type":"text", "text":"prior user"}]},
            {"role":"assistant", "content":[{"type":"tool_use", "id":"prior-read", "name":"read", "input":{"file_path":"image.png"}}]},
            {"role":"user", "content":[{"type":"tool_result", "tool_use_id":"prior-read", "content":"prior native tool output"}, {"type":"image", "media_type":"image/png", "data":"historical-image"}]},
            {"role":"assistant", "content":[{"type":"text", "text":"prior answer"}]},
            {"role":"user", "content":[{"type":"text", "text":"actual new task"}, {"type":"image", "media_type":"image/png", "data":"current-image"}]}
        ])).unwrap();
        for message in &original {
            agent.add_message(message.role.clone(), message.content.clone());
        }
        for step in 0..2 {
            if step == 1 {
                agent.add_message(Role::User, user_text("second relay task"));
            }
            if streaming {
                let (tx, _rx) = tokio_mpsc::unbounded_channel();
                agent.run_turn_streaming_mpsc(tx).await.unwrap();
            } else {
                assert_eq!(agent.run_turn(false).await.unwrap(), "relay final answer");
            }
            let requests = provider.requests.lock().unwrap();
            assert_eq!(requests.len(), step + 1);
            let (messages, system) = &requests[step];
            assert_eq!(system, "saved relay system override");
            assert!(
                messages.windows(original.len()).any(|window| {
                    window.iter().zip(&original).all(|(actual, expected)| {
                        actual.role == expected.role
                            && serde_json::to_value(&actual.content).unwrap()
                                == serde_json::to_value(&expected.content).unwrap()
                    })
                }),
                "outer native-agent routing dropped structured history"
            );
            if step == 1 {
                let json = serde_json::to_value(messages).unwrap().to_string();
                assert!(json.contains("relay final answer"));
                assert!(json.contains("second relay task"));
                assert!(json.contains("prior native tool output"));
                assert!(json.contains("historical-image"));
                assert!(json.contains("current-image"));
            }
        }
    }
}
