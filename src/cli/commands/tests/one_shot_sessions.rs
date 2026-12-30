// Purpose: Check follow-up limits and session cleanup in all output modes.
// Invariants: Cleanup keeps the original command error.
// Outbound module/file tree:
// src/cli/commands/tests/one_shot_sessions.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── external: tokio_stream [test]
// └── src/cli/commands_tests.rs
use super::*;

#[tokio::test]
async fn incomplete_todo_followups_stop_after_three_in_all_output_modes() {
    check_followup_dispatch_all_modes(false).await;
}

#[tokio::test]
async fn run_delivery_pokes_once_for_goal_without_items_in_all_output_modes() {
    check_followup_dispatch_all_modes(true).await;
}

async fn check_followup_dispatch_all_modes(goal_only: bool) {
    let _guard = crate::storage::lock_test_env();
    let _saved = SavedEnv::capture(&[
        "JCODE_HOME",
        "JCODE_RUN_AUTO_POKE",
        "JCODE_RUN_AUTO_POKE_MAX_TURNS",
    ]);
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());
    // A generous global cap must not override the per-state cap.
    crate::env::set_var("JCODE_RUN_AUTO_POKE_MAX_TURNS", "10");
    for enabled in [true, false] {
        crate::env::set_var("JCODE_RUN_AUTO_POKE", if enabled { "1" } else { "0" });
        for mode in ["plain", "capture", "ndjson"] {
            // Replies that call a tool keep upstream's tool-free guard
            // (2b394745f8) out of the way, so the 3-attempt cap ends the run.
            let provider: Arc<dyn Provider> = if goal_only {
                Arc::new(TestProvider)
            } else {
                Arc::new(ToolThenTextProvider)
            };
            let registry = Registry::new(provider.clone()).await;
            let mut agent = crate::agent::Agent::new(provider.clone(), registry);
            if goal_only {
                crate::todo::save_goals(agent.session_id(), &[run_delivery_goal("ship")]).unwrap();
            } else {
                crate::todo::save_todos(
                    agent.session_id(),
                    &[test_todo("open", "pending", "high", None, None)],
                )
                .unwrap();
            }
            // Exercise the actual CLI output dispatcher, not only the local
            // loop helpers. Daemon-owned continuation must not accidentally
            // disable this standalone Agent's follow-ups in any output mode.
            run_single_message_with_agent(
                &mut agent,
                provider,
                "go".into(),
                mode == "capture",
                mode == "ndjson",
            )
            .await
            .unwrap();
            let session = crate::session::Session::load(agent.session_id()).unwrap();
            let followups = session
                .messages
                .iter()
                .filter(|message| {
                    message.role == crate::message::Role::User
                        && message.content.iter().any(|block| {
                            matches!(block,
                                crate::message::ContentBlock::Text { text, .. }
                                    if crate::todo::is_auto_poke_message(text)
                            )
                        })
                })
                .count();
            assert_eq!(
                followups,
                match (enabled, goal_only) {
                    (false, _) => 0,
                    (true, true) => 1,
                    (true, false) => 3,
                },
                "{mode}, enabled={enabled}, goal_only={goal_only}"
            );
        }
    }
}

#[tokio::test]
async fn one_shot_output_modes_close_sessions_and_clear_active_pid_markers() {
    let _guard = crate::storage::lock_test_env();
    let _saved = SavedEnv::capture(&["JCODE_HOME", "JCODE_RUN_AUTO_POKE"]);
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());
    crate::env::set_var("JCODE_RUN_AUTO_POKE", "0");

    for (mode, emit_json, emit_ndjson) in [
        ("plain", false, false),
        ("json", true, false),
        ("ndjson", false, true),
    ] {
        let provider: Arc<dyn Provider> = Arc::new(TestProvider);
        let registry = Registry::new(provider.clone()).await;
        let mut agent = crate::agent::Agent::new(provider.clone(), registry);
        let session_id = agent.session_id().to_string();
        let marker = crate::storage::active_pids_dir()
            .expect("active PID directory")
            .join(&session_id);
        assert!(marker.exists(), "{mode} session should start active");

        run_single_message_with_agent(
            &mut agent,
            provider,
            "Return the test response.".into(),
            emit_json,
            emit_ndjson,
        )
        .await
        .unwrap_or_else(|error| panic!("{mode} run failed: {error:#}"));

        assert!(
            !marker.exists(),
            "{mode} run left an active PID marker behind"
        );
        let persisted = crate::session::Session::load(&session_id)
            .unwrap_or_else(|error| panic!("load {mode} session: {error:#}"));
        assert!(
            matches!(persisted.status, crate::session::SessionStatus::Closed),
            "{mode} run persisted status {:?}",
            persisted.status
        );
        assert!(
            !crate::session::find_recent_crashed_sessions()
                .iter()
                .any(|(id, _)| id == &session_id),
            "{mode} run was rediscovered as a stale-PID crash"
        );
    }
}

#[tokio::test]
async fn resumed_one_shot_closes_the_restored_session() {
    let _guard = crate::storage::lock_test_env();
    let _saved = SavedEnv::capture(&["JCODE_HOME", "JCODE_RUN_AUTO_POKE"]);
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());
    crate::env::set_var("JCODE_RUN_AUTO_POKE", "0");

    let provider: Arc<dyn Provider> = Arc::new(TestProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut original = crate::agent::Agent::new(provider.clone(), registry);
    original
        .run_once_capture("Seed the resumed one-shot session.")
        .await
        .expect("seed resumed session");
    let session_id = original.session_id().to_string();
    original.mark_closed();
    drop(original);

    let registry = Registry::new(provider.clone()).await;
    let mut resumed = crate::agent::Agent::new(provider.clone(), registry);
    restore_agent_session_if_requested(&mut resumed, Some(&session_id))
        .expect("restore one-shot session");
    let marker = crate::storage::active_pids_dir()
        .expect("active PID directory")
        .join(&session_id);
    assert!(
        marker.exists(),
        "restored session should be active while running"
    );
    // An approval the dead daemon left open: this prompt lifts its refusal.
    let lost = temp.path().join("lost-approvals").join(&session_id);
    crate::storage::write_bytes(&lost, b"").expect("lost approval");

    run_single_message_with_agent(
        &mut resumed,
        provider,
        "Finish the resumed one-shot session.".into(),
        true,
        false,
    )
    .await
    .expect("run resumed one-shot session");

    assert!(!marker.exists(), "resumed run left its active PID marker");
    assert!(!lost.exists(), "a typed prompt lifts the refusal");
    let persisted = crate::session::Session::load(&session_id).expect("load resumed session");
    assert!(matches!(
        persisted.status,
        crate::session::SessionStatus::Closed
    ));
    assert!(
        !crate::session::find_recent_crashed_sessions()
            .iter()
            .any(|(id, _)| id == &session_id),
        "resumed run was rediscovered as a stale-PID crash"
    );
}

#[tokio::test]
async fn one_shot_cleanup_preserves_the_original_command_error() {
    let _guard = crate::storage::lock_test_env();
    let _saved = SavedEnv::capture(&["JCODE_HOME", "JCODE_RUN_AUTO_POKE"]);
    let temp = tempfile::tempdir().expect("tempdir");
    crate::env::set_var("JCODE_HOME", temp.path());
    crate::env::set_var("JCODE_RUN_AUTO_POKE", "0");

    for (mode, emit_json, emit_ndjson) in [
        ("plain", false, false),
        ("json", true, false),
        ("ndjson", false, true),
    ] {
        let provider: Arc<dyn Provider> = Arc::new(FailingTestProvider);
        let registry = Registry::new(provider.clone()).await;
        let mut agent = crate::agent::Agent::new(provider.clone(), registry);
        let session_id = agent.session_id().to_string();
        let marker = crate::storage::active_pids_dir()
            .expect("active PID directory")
            .join(&session_id);

        let error = match run_single_message_with_agent(
            &mut agent,
            provider,
            "Fail this run.".into(),
            emit_json,
            emit_ndjson,
        )
        .await
        {
            Ok(()) => panic!("{mode} provider failure should remain the command result"),
            Err(error) => error,
        };

        assert!(
            error.to_string().contains("one-shot sentinel failure"),
            "{mode} changed the original error: {error:#}"
        );
        assert!(
            !marker.exists(),
            "failed {mode} run left an active PID marker"
        );
        let persisted = crate::session::Session::load(&session_id)
            .unwrap_or_else(|error| panic!("load failed {mode} session: {error:#}"));
        assert!(matches!(
            persisted.status,
            crate::session::SessionStatus::Closed
        ));
    }
}

/// Answers each user message with a `true` bash call, then text.
struct ToolThenTextProvider;

#[async_trait]
impl Provider for ToolThenTextProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let answered = messages.last().is_some_and(|message| {
            message
                .content
                .iter()
                .any(|block| matches!(block, crate::message::ContentBlock::ToolResult { .. }))
        });
        let events = if answered {
            vec![
                StreamEvent::TextDelta("ok".into()),
                StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".into()),
                },
            ]
        } else {
            vec![
                StreamEvent::ToolUseStart {
                    id: format!("call-{}", messages.len()),
                    name: "bash".into(),
                },
                StreamEvent::ToolInputDelta(serde_json::json!({"command": "true"}).to_string()),
                StreamEvent::ToolUseEnd,
                StreamEvent::MessageEnd {
                    stop_reason: Some("tool_use".into()),
                },
            ]
        };
        Ok(Box::pin(tokio_stream::iter(events.into_iter().map(Ok))))
    }

    fn name(&self) -> &str {
        "tool-then-text"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

struct FailingTestProvider;

#[async_trait]
impl Provider for FailingTestProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Err(anyhow::anyhow!("one-shot sentinel failure"))
    }

    fn name(&self) -> &str {
        "failing-test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}
