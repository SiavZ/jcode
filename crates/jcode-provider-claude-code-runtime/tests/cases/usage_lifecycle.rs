// Purpose: Drop one session while observing another live session’s CLI quota registration.
// Invariants: Release exactly the evicted session’s usage ownership.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/usage_lifecycle.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: uuid [test]
//! Purpose: release evicted sessions' quota ownership while preserving other live sessions.
use super::*;

/// Its `ratelimit` prompt starts the Agent tool first, and never ends it.
fn limit_while_a_subagent_runs(fake: &Fake) {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let limit = "    elif cmd == \"ratelimit\":\n";
    let agent = r#"        send({"type": "assistant", "parent_tool_use_id": None, "session_id": session_id,
              "message": {"id": "msg_task", "role": "assistant", "content": [
                  {"type": "tool_use", "id": "toolu_task", "name": "Agent", "input": {"prompt": "push"}}]}})
"#;
    let script = std::fs::read_to_string(tests.join("fake_claude.py")).unwrap();
    assert!(script.contains(limit));
    let script = script.replace(limit, &format!("{limit}{agent}"));
    std::fs::write(fake.root.join("fake_claude.py"), script).unwrap();
    let startup = "fake_claude_startup.py";
    std::fs::copy(tests.join(startup), fake.root.join(startup)).unwrap();
    #[cfg(not(windows))]
    {
        let wrapper = fake.root.join("claude");
        let text = std::fs::read_to_string(&wrapper).unwrap();
        let (tests, root) = (tests.display().to_string(), fake.root.display().to_string());
        std::fs::write(&wrapper, text.replace(&tests, &root)).unwrap();
    }
}

/// The server never resends a limited turn that started a tool. Its only sign
/// of one still running at the limit is this start: no result follows, and a
/// fresh process would send the prompt again.
#[tokio::test]
async fn b8d2_1_subagent_limit_then_restart() {
    let fake = Fake::new();
    limit_while_a_subagent_runs(&fake);
    let provider = fake.provider();
    let messages = [Message::user("ratelimit deploy the release")];
    let events = run_turn(&provider, &messages, None).await;
    provider.shutdown().await;
    let at = |wanted: fn(&StreamEvent) -> bool| events.iter().position(wanted);
    let started = at(|e| matches!(e, StreamEvent::ToolUseStart { .. }));
    let limited = at(|e| matches!(e, StreamEvent::Error { .. }));
    assert!(started.is_some() && started < limited, "{events:?}");
    assert!(at(|e| matches!(e, StreamEvent::ToolResult { .. })).is_none());

    let restarted = fake.provider();
    run_turn(&restarted, &messages, None).await;
    restarted.shutdown().await;
    let inputs = fake.inputs();
    let prompts = inputs.iter().filter(|i| i["message"]["type"] == "user");
    assert_eq!(prompts.count(), 2);
}

#[tokio::test]
async fn dropping_sessions_releases_only_their_own_usage_registration() {
    let fake = Fake::new();
    let instance = format!("drop-{}", uuid::Uuid::new_v4());
    let settings = ClaudeCodeSettings {
        default_instance: instance.clone(),
        instances: vec![ClaudeCodeInstance {
            id: instance.clone(),
            ..Default::default()
        }],
        ..fake.settings()
    };
    let first = ClaudeCodeProvider::with_settings(settings.clone());
    let second = ClaudeCodeProvider::with_settings(settings);
    for provider in [&first, &second] {
        let events = run_turn(provider, &[Message::user("text please")], None).await;
        assert!(errors(&events).is_empty(), "{events:?}");
    }
    let has_usage = || {
        jcode_provider_core::cli_usage::cli_account_usage()
            .iter()
            .any(|usage| usage.instance_id == instance && !usage.windows.is_empty())
    };
    assert!(has_usage());
    drop(first);
    tokio::task::yield_now().await;
    assert!(
        has_usage(),
        "evicting one session must preserve the other live login owner"
    );
    drop(second);
    tokio::time::timeout(Duration::from_secs(5), async {
        while has_usage() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("evicting the last session must release its quota report without shutdown");
}
