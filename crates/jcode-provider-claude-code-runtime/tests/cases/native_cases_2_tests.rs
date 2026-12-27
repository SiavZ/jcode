// Purpose: Exercise cancellation, session resume, instance changes, probes, forks and one-shot usage.
// Invariants: Keep cancelled prompts unsent and never resume an old instance after switching.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_2_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//! Purpose: Keep focused regression cases separate from their shared fixtures.
use super::*;

#[tokio::test]
async fn unknown_resume_id_falls_back_to_a_new_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut stream = provider
        .complete(
            &[Message::user("session")],
            &tools(),
            SYSTEM,
            Some("6f1d2c3b-0000-4000-8000-000000000000"),
        )
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Ok(Some(item)) = tokio::time::timeout(Duration::from_secs(20), stream.next()).await {
        let event = item.unwrap();
        let done = matches!(event, StreamEvent::MessageEnd { .. });
        events.push(event);
        if done {
            break;
        }
    }
    assert!(text(&events).starts_with("session:new:"), "{events:?}");
    assert_eq!(
        fake.launches().len(),
        2,
        "failed resume, then a new session"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn dropping_the_stream_interrupts_and_keeps_the_child() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut stream = provider
        .complete(&[Message::user("slow")], &tools(), SYSTEM, None)
        .await
        .unwrap();
    // Wait for the turn to start, then cancel like Esc does.
    let first = tokio::time::timeout(Duration::from_secs(20), stream.next())
        .await
        .unwrap();
    assert!(first.is_some());
    drop(stream);
    let events = run_turn(
        &provider,
        &[Message::user("slow"), Message::user("text")],
        None,
    )
    .await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1, "interrupt keeps the child alive");
    provider.shutdown().await;
}

#[tokio::test]
async fn cancelling_before_the_turn_sends_never_delivers_the_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    // A conversation with earlier context, so the first send would carry a
    // transcript. Cancelling before it sends must not record that history as
    // seen, or the next request drops the earlier context.
    let history = [
        Message::user("earlier-context-xyz"),
        Message::assistant_text("ok"),
        Message::user("cancel-me"),
    ];
    let stream = provider
        .complete(&history, &tools(), SYSTEM, None)
        .await
        .unwrap();
    // Cancel before consuming any event: the CLI start handshake is still in
    // flight, so the turn must see the closed stream and skip the send.
    drop(stream);
    // The next cumulative request must resend the earlier context, because the
    // cancelled turn delivered nothing to the child.
    let next = [
        Message::user("earlier-context-xyz"),
        Message::assistant_text("ok"),
        Message::user("text"),
    ];
    let events = run_turn(&provider, &next, None).await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1, "the started child is reused");
    assert!(
        fake.inputs()
            .iter()
            .all(|row| !row.to_string().contains("cancel-me")),
        "the cancelled prompt must never reach the CLI: {:?}",
        fake.inputs()
    );
    assert!(
        fake.inputs()
            .iter()
            .any(|row| row.to_string().contains("earlier-context-xyz")),
        "earlier context must be resent after a before-send cancel: {:?}",
        fake.inputs()
    );
    provider.shutdown().await;
}

/// A provider with a second account, `personal`, and that account's home.
pub(super) fn with_personal_account(fake: &Fake) -> (ClaudeCodeProvider, PathBuf) {
    let other_home = fake.root.join("personal");
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        instances: vec![
            ClaudeCodeInstance {
                id: "default".into(),
                ..ClaudeCodeInstance::default()
            },
            ClaudeCodeInstance {
                id: "personal".into(),
                home: Some(other_home.display().to_string()),
                env: [("CLAUDE_CODE_SUBAGENT_MODEL".into(), "haiku".into())].into(),
                ..ClaudeCodeInstance::default()
            },
        ],
        ..fake.settings()
    });
    (provider, other_home)
}

/// The account changes while the old account's child holds a follow-up. The
/// other account never resumes that session; it gets jcode's history.
#[tokio::test]
async fn wake_after_an_account_switch_continues_on_the_other_account() {
    let fake = Fake::new();
    let (provider, other_home) = with_personal_account(&fake);
    let wake = wake_after(&provider, "session-fake-account", "selfdone").await;
    provider
        .set_account_pin(
            AccountProviderKind::ClaudeCode,
            Some(AccountPin::new("personal", None)),
        )
        .unwrap();
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
    let launches = fake.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(
        launches[1]["config_dir"],
        json!(other_home.display().to_string())
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn model_switch_uses_set_model_and_instance_switch_restarts() {
    let fake = Fake::new();
    let (provider, other_home) = with_personal_account(&fake);
    let mut history = vec![Message::user("text")];
    let first = run_turn(&provider, &history, None).await;
    history.push(Message::assistant_text(&text(&first)));
    history.push(Message::user("model"));
    provider.set_model("claude-code:claude-sonnet-5").unwrap();
    let events = run_turn(&provider, &history, None).await;
    assert_eq!(text(&events), "model:claude-sonnet-5");
    assert_eq!(fake.launches().len(), 1, "set_model is a control request");

    provider
        .set_account_pin(
            AccountProviderKind::ClaudeCode,
            Some(AccountPin::new("personal", None)),
        )
        .unwrap();
    assert!(
        provider
            .set_account_pin(
                AccountProviderKind::ClaudeCode,
                Some(AccountPin::new("missing", None)),
            )
            .is_err()
    );
    history.push(Message::assistant_text(&text(&events)));
    history.push(Message::user("session"));
    let events = run_turn(&provider, &history, None).await;
    assert!(
        text(&events).starts_with("session:new:"),
        "another account starts a new Claude session"
    );
    let launches = fake.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(
        launches[1]["config_dir"],
        json!(other_home.display().to_string())
    );
    // Unnamed subagents follow the session's model, so the one launch that
    // served both models pins none. An instance's own subagent model wins.
    let subagent_model = |launch: &Value| {
        let argv = launch["argv"].as_array().unwrap();
        let at = argv.iter().position(|a| a == "--settings").unwrap();
        let settings: Value = serde_json::from_str(argv[at + 1].as_str().unwrap()).unwrap();
        assert_eq!(
            settings["deniedMcpServers"][0]["serverName"],
            "claude-peers"
        );
        settings["env"].clone()
    };
    assert_eq!(
        subagent_model(&launches[0]),
        json!({"CLAUDE_CODE_DISABLE_EXPLORE_INHERIT_CAP": "1", "CLAUDE_CODE_SUBAGENT_MODEL": "inherit"})
    );
    assert_eq!(
        subagent_model(&launches[1]),
        json!({"CLAUDE_CODE_DISABLE_EXPLORE_INHERIT_CAP": "1", "CLAUDE_CODE_SUBAGENT_MODEL": "haiku"})
    );
    assert_eq!(
        provider.resolved_account_label(AccountProviderKind::ClaudeCode),
        Some("personal".into())
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn supplied_system_prompt_reaches_claude_and_a_change_restarts_with_resume() {
    let fake = Fake::new();
    let provider = fake.provider();
    let french = "Answer in French.";
    let mut history = vec![Message::user("system")];
    let events = run_turn_with_system(&provider, french, &history, None).await;
    let reply = text(&events);
    assert!(
        reply.starts_with("system:You are running inside jcode"),
        "{reply}"
    );
    assert!(reply.ends_with("\n\nAnswer in French."), "{reply}");

    history.push(Message::assistant_text(&reply));
    history.push(Message::user("text"));
    let second = run_turn_with_system(&provider, french, &history, None).await;
    assert_eq!(
        fake.launches().len(),
        1,
        "same instructions reuse the child"
    );

    history.push(Message::assistant_text(&text(&second)));
    history.push(Message::user("system"));
    let events = run_turn_with_system(&provider, "Answer in German.", &history, None).await;
    assert!(
        text(&events).ends_with("\n\nAnswer in German."),
        "{events:?}"
    );
    let launches = fake.launches();
    assert_eq!(launches.len(), 2, "new instructions restart the child");
    assert!(
        launches[1]["argv"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a.as_str().unwrap().starts_with("--resume=")),
        "the restarted child keeps the Claude session"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn session_working_dir_becomes_the_child_cwd_and_is_not_appended() {
    let fake = Fake::new();
    let provider = fake.provider();
    let dir = tempfile::tempdir().unwrap();
    let system = format!(
        "{}\n\nAnswer in French.",
        jcode_base::prompt::own_prompt_session_context(&dir.path().display().to_string())
    );
    let events = run_turn_with_system(&provider, &system, &[Message::user("system")], None).await;
    assert_eq!(
        text(&events),
        format!("system:{JCODE_APPEND_SYSTEM_PROMPT}\n\nAnswer in French.")
    );
    let cwd = fake.launches()[0]["cwd"].as_str().unwrap().to_string();
    assert_eq!(Path::new(&cwd), dir.path().canonicalize().unwrap());
    provider.shutdown().await;
}

#[tokio::test]
async fn instance_switch_ignores_the_agents_stale_resume_id() {
    // The agent keeps passing the last SessionId it saw as
    // resume_session_id. After switching accounts that id belongs to the old
    // instance and must not be resumed under the new one.
    let fake = Fake::new();
    let (provider, _) = with_personal_account(&fake);
    let first = run_turn(&provider, &[Message::user("session")], None).await;
    let old_session = text(&first).trim_start_matches("session:new:").to_string();
    provider
        .set_account_pin(
            AccountProviderKind::ClaudeCode,
            Some(AccountPin::new("personal", None)),
        )
        .unwrap();
    let history = [
        Message::user("session"),
        Message::assistant_text(&text(&first)),
        Message::user("echo-prompt"),
    ];
    let mut stream = provider
        .complete(&history, &tools(), SYSTEM, Some(&old_session))
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Ok(Some(item)) = tokio::time::timeout(Duration::from_secs(20), stream.next()).await {
        let event = item.unwrap();
        let done = matches!(event, StreamEvent::MessageEnd { .. });
        events.push(event);
        if done {
            break;
        }
    }
    let launches = fake.launches();
    assert_eq!(launches.len(), 2);
    let argv: Vec<&str> = launches[1]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        !argv.iter().any(|a| a.starts_with("--resume=")),
        "new account must not resume the old account's session: {argv:?}"
    );
    assert!(argv.iter().any(|a| a.starts_with("--session-id=")));
    // The new session gets the conversation so far.
    assert!(
        text(&events).contains("previous_conversation"),
        "{events:?}"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn complete_simple_uses_a_one_shot_child() {
    let fake = Fake::new();
    let provider = fake.provider();
    let out = provider
        .complete_simple("summarize this", "be brief")
        .await
        .unwrap();
    assert_eq!(out, "oneshot:summarize this");
    let argv = fake.launches()[0]["argv"].clone();
    let argv: Vec<&str> = argv
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(argv.contains(&"-p"));
    assert!(
        argv.windows(2)
            .any(|w| w == ["--system-prompt", "be brief"])
    );
}

#[tokio::test]
async fn complete_simple_with_usage_uses_one_shot_and_preserves_failed_usage() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (text, usage) = provider
        .complete_simple_with_usage("text", "be brief")
        .await
        .unwrap();
    assert_eq!(text, "oneshot:text");
    assert_eq!(usage.input_tokens, Some(11));
    assert_eq!(usage.output_tokens, Some(7));
    assert_eq!(usage.cache_read_input_tokens, Some(23));
    assert_eq!(usage.cache_creation_input_tokens, Some(13));
    assert_eq!(usage.requested_model, Some(provider.model()));
    assert_eq!(
        usage.resolved_model.as_deref(),
        Some("claude-haiku-4-5-20251001")
    );
    for prompt in ["authfail", "exitfail"] {
        let error = provider
            .complete_simple_with_usage(prompt, "be brief")
            .await
            .unwrap_err();
        let failure = error
            .downcast_ref::<jcode_provider_core::SimpleCompletionError>()
            .unwrap();
        assert_eq!(failure.usage.input_tokens, Some(11));
        assert_eq!(failure.usage.output_tokens, Some(7));
        assert_eq!(failure.provider, "claude-code");
        if prompt == "authfail" {
            assert!(error.to_string().contains("auth login"));
        }
    }
    let launches = fake.launches();
    assert_eq!(launches.len(), 3);
    for launch in launches {
        let argv = launch["argv"].as_array().unwrap();
        assert!(argv.contains(&json!("-p")));
        assert!(argv.contains(&json!("--no-session-persistence")));
        assert!(argv.windows(2).any(|w| w == [json!("--tools"), json!("")]));
    }
}

#[tokio::test]
async fn probe_reports_identity_without_a_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let identity = provider
        .probe_identity(&ClaudeCodeInstance::implicit_default())
        .await
        .unwrap();
    assert_eq!(identity.email.as_deref(), Some("fake@example.com"));
    assert_eq!(identity.subscription.as_deref(), Some("Claude Max"));
    assert_eq!(identity.models, vec!["claude-opus-5-5", "claude-sonnet-5"]);
    let usage = identity.usage;
    let windows: Vec<(&str, f32)> = usage
        .windows
        .iter()
        .map(|w| (w.name.as_str(), w.percent))
        .collect();
    assert_eq!(
        windows,
        vec![
            ("5-hour window", 42.0),
            ("7-day window", 17.0),
            ("7-day window (Fable)", 3.0)
        ]
    );
    // Cached: a second probe does not spawn again.
    provider
        .probe_identity(&ClaudeCodeInstance::implicit_default())
        .await
        .unwrap();
    assert_eq!(fake.launches().len(), 1);
}

#[tokio::test]
async fn forks_get_their_own_child() {
    let fake = Fake::new();
    let provider = fake.provider();
    run_turn(&provider, &[Message::user("text")], None).await;
    let fork = provider.fork();
    assert!(fork.handles_tools_internally());
    let mut stream = fork
        .complete(&[Message::user("text")], &tools(), SYSTEM, None)
        .await
        .unwrap();
    while let Ok(Some(item)) = tokio::time::timeout(Duration::from_secs(20), stream.next()).await {
        if matches!(item.unwrap(), StreamEvent::MessageEnd { .. }) {
            break;
        }
    }
    assert_eq!(fake.launches().len(), 2);
    provider.shutdown().await;
}
