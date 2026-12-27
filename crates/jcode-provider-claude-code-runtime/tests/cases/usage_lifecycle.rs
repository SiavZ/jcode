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
    for module in ["fake_claude_startup.py", "fake_claude_steer.py"] {
        std::fs::copy(tests.join(module), fake.root.join(module)).unwrap();
    }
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

/// The generic limit error: no reset time is known.
const NO_RESET: &str = "usage limit reached. Send the message again";

/// Errors of the turn that sends the last of `prompts` after the earlier ones.
async fn limit_turn(provider: &ClaudeCodeProvider, prompts: &[&str]) -> Vec<(String, Option<u64>)> {
    let messages: Vec<Message> = prompts.iter().map(|p| Message::user(p)).collect();
    errors(&run_turn(provider, &messages, None).await)
}

fn assert_keeps_reset(errs: &[(String, Option<u64>)]) {
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].0.contains("5-hour limit reached"), "{errs:?}");
    assert!(
        errs[0]
            .0
            .contains("[account-usage-limit resets_at=4102444800]"),
        "{errs:?}"
    );
    assert!(errs[0].1.unwrap() > 3600, "{errs:?}");
}

/// Claude Code rejects a second prompt with no new `rate_limit_event`. The
/// error keeps the reset this child reported, so the client can resume then.
#[tokio::test]
async fn repeated_limit_without_an_event_keeps_the_reset_time() {
    let fake = Fake::new();
    let provider = fake.provider();
    assert_keeps_reset(&limit_turn(&provider, &["limit"]).await);
    assert_keeps_reset(&limit_turn(&provider, &["limit", "limit 0"]).await);
    assert_eq!(fake.launches().len(), 1);
    provider.shutdown().await;
}

/// The same for Claude Code's own follow-up, held until a wake adopts it.
#[tokio::test]
async fn adopted_follow_up_rejected_again_keeps_the_reset_time() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut history = vec![Message::user("limit"), Message::user("selflimit 0")];
    run_turn(&provider, &history[..1], None).await;
    let wake = wake_and_turn(&provider, "session-fake-relimit", &history)
        .await
        .0;
    tokio::time::sleep(Duration::from_millis(300)).await;
    history.extend([Message::assistant_text("started"), Message::user(&wake)]);
    assert_keeps_reset(&errors(&run_turn(&provider, &history, None).await));
    assert_eq!(fake.launches().len(), 1);
    provider.shutdown().await;
}

/// No reset is invented or borrowed: none was reported, the reported one has
/// passed, or it was another account's.
#[tokio::test]
async fn repeated_limit_reuses_no_reset_that_does_not_apply() {
    let fake = Fake::new();
    let silent = fake.provider();
    let expired = fake.provider();
    limit_turn(&expired, &["limit 1"]).await;
    let switched = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: "a".into(),
        instances: ["a", "b"]
            .map(|id| ClaudeCodeInstance {
                id: id.into(),
                home: Some(fake.root.join(id).display().to_string()),
                ..Default::default()
            })
            .into(),
        ..fake.settings()
    });
    assert_keeps_reset(&limit_turn(&switched, &["limit"]).await);
    switched
        .set_account_pin(
            AccountProviderKind::ClaudeCode,
            Some(AccountPin::new("b", None)),
        )
        .unwrap();
    // Only the other account's turn starts a CLI: the expired reset is the
    // live child's own.
    for (provider, prompts, launches) in [
        (&silent, &["limit 0"][..], 1),
        (&expired, &["limit 1", "limit 0"], 0),
        (&switched, &["limit", "limit 0"], 1),
    ] {
        let before = fake.launches().len();
        let errs = limit_turn(provider, prompts).await;
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].0.contains(NO_RESET), "{errs:?}");
        assert_eq!(errs[0].1, None, "{errs:?}");
        assert_eq!(fake.launches().len() - before, launches, "{prompts:?}");
        provider.shutdown().await;
    }
}

/// A reset too close to switch accounts for is still a usage limit, so the
/// daemon resumes the turn. Both when first reported and when repeated.
#[tokio::test]
async fn limit_about_to_reset_is_resumable_without_an_account_switch() {
    use jcode_provider_core::{FailoverDecision, usage_limit_resume::usage_limit_hint_from_text};
    let fake = Fake::new();
    let provider = fake.provider();
    let now = || chrono::Utc::now().timestamp();
    let first = format!("limit {}", now() + 100);
    let mut failures = Vec::new();
    for prompts in [&[first.as_str()][..], &[first.as_str(), "limit 0"]] {
        let errs = limit_turn(&provider, prompts).await;
        assert_eq!(errs.len(), 1, "{errs:?}");
        let (message, retry) = &errs[0];
        let retry = retry.expect("the reset is known");
        assert!((1..=100).contains(&retry), "{errs:?}");
        // What the daemon checks before it moves a turn to another account.
        let limit = jcode_provider_core::classify_account_usage_limit(message);
        assert_eq!(limit, None, "{message}");
        let decision = jcode_provider_core::classify_failover_error_message(message);
        assert_eq!(decision, FailoverDecision::None, "{message}");
        let hint = usage_limit_hint_from_text(message, now());
        if hint.and_then(|hint| hint.reset_in_secs()) < Some(retry) {
            failures.push(format!("{prompts:?}: {message} hint={hint:?}"));
        }
    }
    assert_eq!(fake.launches().len(), 1);
    provider.shutdown().await;
    assert!(failures.is_empty(), "{failures:#?}");
}
