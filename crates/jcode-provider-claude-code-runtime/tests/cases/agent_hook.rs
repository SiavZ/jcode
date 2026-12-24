// Purpose: Check the foreground environment, hook registration and hook answers of T3 Code sessions.
// Invariants: Sessions without a t3-code server keep their launch unchanged and every hook callback is answered.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/agent_hook.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use jcode_provider_core::SessionLaunchContext;

const FINISHED: &str = "That agent has finished; a message would resume it in the background. Call Agent with run_in_background:false and tell the new agent what it needs from the earlier one, or use mcp__t3-code__delegate_task for a background agent.";
const DENIED: &str = "Use mcp__t3-code__delegate_task for a background agent, or call Agent with run_in_background:false.";

/// Clears the variable for one test, whoever started the test run.
struct ForkEnv(Option<std::ffi::OsString>);

impl ForkEnv {
    const KEY: &str = "CLAUDE_CODE_FORK_SUBAGENT";

    fn cleared() -> Self {
        let previous = jcode_env::var_os(Self::KEY);
        jcode_base::env::remove_var(Self::KEY);
        Self(previous)
    }
}

impl Drop for ForkEnv {
    fn drop(&mut self) {
        match self.0.take() {
            Some(previous) => jcode_base::env::set_var(Self::KEY, previous),
            None => jcode_base::env::remove_var(Self::KEY),
        }
    }
}

fn host_server(provider: &ClaudeCodeProvider, name: &str) {
    let mut context = SessionLaunchContext::default();
    context.mcp_servers.insert(
        name.into(),
        json!({"type": "http", "url": "http://127.0.0.1:9/mcp"}),
    );
    provider.bind_session_context(&context);
}

/// The fork variable and the `initialize` request of a child with `server`.
async fn launched_with(settings: ClaudeCodeSettings, fake: &Fake, server: &str) -> (Value, Value) {
    let provider = ClaudeCodeProvider::with_settings(settings);
    host_server(&provider, server);
    run_turn(&provider, &[Message::user("text")], None).await;
    provider.shutdown().await;
    let init = fake
        .inputs()
        .into_iter()
        .map(|row| row["message"]["request"].clone())
        .rfind(|request| request["subtype"] == "initialize")
        .unwrap();
    (
        fake.launches().last().unwrap()["fork_subagent"].clone(),
        init,
    )
}

#[tokio::test]
async fn only_a_t3_session_gets_foreground_agents_and_the_agent_hook() {
    let _lock = jcode_base::storage::lock_test_env();
    let _env = ForkEnv::cleared();
    let fake = Fake::new();
    let (fork, plain) = launched_with(fake.settings(), &fake, "other").await;
    assert!(fork.is_null(), "{fork}");
    let mut rest = plain.clone();
    let prompt = rest.as_object_mut().unwrap().remove("appendSystemPrompt");
    assert!(prompt.is_some_and(|prompt| prompt.is_string()));
    assert_eq!(
        rest,
        json!({"subtype": "initialize", "sdkMcpServers": ["jcode"]})
    );

    let (fork, mut hosted) = launched_with(fake.settings(), &fake, "t3-code").await;
    assert_eq!(fork, "0");
    assert_eq!(
        hosted.as_object_mut().unwrap().remove("hooks"),
        Some(json!({"PreToolUse": [
            {"matcher": "Agent", "hookCallbackIds": ["jcode-agent-foreground"]},
            {"matcher": "SendMessage", "hookCallbackIds": ["jcode-agent-foreground"]}
        ]}))
    );
    assert_eq!(hosted, plain, "nothing else changes");
}

#[tokio::test]
async fn an_inherited_or_instance_fork_setting_wins() {
    let _lock = jcode_base::storage::lock_test_env();
    let _env = ForkEnv::cleared();
    let fake = Fake::new();
    let mut settings = fake.settings();
    settings.instances = vec![ClaudeCodeInstance {
        id: settings.default_instance.clone(),
        env: [(ForkEnv::KEY.to_string(), "instance".to_string())].into(),
        ..Default::default()
    }];
    let (fork, _) = launched_with(settings, &fake, "t3-code").await;
    assert_eq!(fork, "instance");

    jcode_base::env::set_var(ForkEnv::KEY, "inherited");
    let (fork, _) = launched_with(fake.settings(), &fake, "t3-code").await;
    assert_eq!(fork, "inherited");
}

fn rewritten() -> Value {
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "updatedInput": {"description": "d", "prompt": "p", "run_in_background": false},
    }})
}

#[tokio::test]
async fn agent_calls_in_a_turn_run_in_the_foreground_or_are_refused() {
    let fake = Fake::new();
    let provider = fake.provider();
    host_server(&provider, "t3-code");
    let refused = |reason: &str| {
        json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }})
    };
    for (call, expected) in [
        ("jcode-agent-foreground absent", rewritten()),
        ("jcode-agent-foreground false", json!({})),
        ("jcode-agent-foreground true", refused(DENIED)),
        ("jcode-agent-foreground 7", json!({})),
        ("jcode-agent-foreground no-input", json!({})),
        ("another-hook true", json!({})),
        (
            "jcode-agent-foreground send a15d26fc3f8113dd0",
            refused(FINISHED),
        ),
        ("jcode-agent-foreground send reviewer", json!({})),
    ] {
        let events = run_turn(&provider, &[Message::user(&format!("agent {call}"))], None).await;
        assert!(errors(&events).is_empty(), "{call}: {events:?}");
        let answer: Value = serde_json::from_str(&text(&events)).unwrap();
        assert_eq!(answer, expected, "{call}");
    }
    provider.shutdown().await;
}

async fn assert_answered_between_turns(fake: &Fake) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let answered = fake
            .inputs()
            .iter()
            .any(|row| row["message"]["response"]["response"] == rewritten());
        if answered {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "hook answered");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn an_agent_call_of_an_idle_child_is_answered() {
    let fake = Fake::new();
    let provider = fake.provider();
    host_server(&provider, "t3-code");
    let prompt = Message::user("agent jcode-agent-foreground absent idle");
    run_turn(&provider, &[prompt], None).await;
    assert_answered_between_turns(&fake).await;
    provider.shutdown().await;
}

/// Claude Code starts an agent in a turn of its own. The session is asked to
/// adopt that turn but never does; the hook must not wait for it.
#[tokio::test]
async fn an_agent_call_in_an_unadopted_turn_is_answered_at_once() {
    let fake = Fake::new();
    let provider = fake.provider();
    host_server(&provider, "t3-code");
    let prompt = "agent jcode-agent-foreground absent own-turn";
    wake_after(&provider, "session-fake-agent-hook", prompt).await;
    assert_answered_between_turns(&fake).await;
    provider.shutdown().await;
}
