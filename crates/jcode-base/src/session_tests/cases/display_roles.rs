// Purpose: Verify tool summaries, failed wakes, fork notices and synthetic message roles.
// Invariants: Keep internal context hidden and separate provider history from display-only events.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases/display_roles.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/provider_cache.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/session/render/tools.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── external: chrono [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn test_summarize_tool_calls_includes_tool_only_assistant_messages() {
    let mut session = Session::create_with_id(
        "session_tool_summary_test".to_string(),
        None,
        Some("tool summary test".to_string()),
    );

    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "tool_1".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({
                "command": "pwd"
            }),
            thought_signature: None,
        }],
    );

    let summaries = summarize_tool_calls(&session, 10);
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].tool_name, "bash");
    assert!(summaries[0].brief_output.contains("pwd"));
}

#[test]
fn failed_wake_error_survives_roundtrip_without_provider_context_pollution() {
    let mut session = Session::create(None, None);
    session.add_message_with_display_role(
        Role::User,
        vec![ContentBlock::Text {
            text: "wake worker".into(),
            cache_control: None,
        }],
        Some(StoredDisplayRole::System),
    );
    let wake_time = session.messages[0].timestamp.unwrap();
    let error =
        "request failed: invalid_request_error: No tool call found for function call output";
    session.record_replay_display_message("error", None, error);
    session.replay_events[0].timestamp = wake_time + chrono::Duration::seconds(1);

    let reloaded: Session = serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
    assert_eq!(reloaded.messages.len(), 1);
    let rendered = render_messages(&reloaded);
    assert_eq!(rendered.len(), 2);
    assert_eq!(rendered[0].content, "wake worker");
    assert_eq!(rendered[1].role, "error");
    assert_eq!(rendered[1].content, error);
    assert_eq!(rendered[1].stored_index, None);

    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "next turn".into(),
            cache_control: None,
        }],
    );
    session.messages[1].timestamp = Some(wake_time + chrono::Duration::seconds(2));
    session.record_replay_display_message("error", None, "second failure");
    session.replay_events[1].timestamp = wake_time + chrono::Duration::seconds(3);
    // Unrelated replay records must not get duplicated into ordinary history.
    session.record_replay_display_message("system", None, "replay-only notice");
    let rendered = render_messages(&session);
    assert_eq!(
        rendered
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>(),
        vec!["wake worker", error, "next turn", "second failure"]
    );
    assert_eq!(session.messages.len(), 2);
}

#[test]
fn failed_wake_errors_follow_compacted_history_window() {
    let mut session = Session::create(None, None);
    let start = chrono::Utc::now();
    for turn in 0..20 {
        for response in 0..5 {
            let index = session.messages.len();
            session.add_message(
                if response == 0 {
                    Role::User
                } else {
                    Role::Assistant
                },
                vec![ContentBlock::Text {
                    text: format!("turn {turn} message {response}"),
                    cache_control: None,
                }],
            );
            session.messages[index].timestamp =
                Some(start + chrono::Duration::seconds(index as i64));
        }
        if matches!(turn, 0 | 18) {
            session.record_replay_display_message("error", None, format!("failure {turn}"));
            session.replay_events.last_mut().unwrap().timestamp = start
                + chrono::Duration::seconds(session.messages.len() as i64 - 1)
                + chrono::Duration::milliseconds(500);
        }
    }
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "current wake".into(),
            cache_control: None,
        }],
    );
    session.messages[100].timestamp = Some(start + chrono::Duration::seconds(100));
    session.record_replay_display_message("error", None, "current failure");
    session.replay_events.last_mut().unwrap().timestamp = start + chrono::Duration::seconds(101);
    session.compaction = Some(
        StoredCompactionState {
            summary_text: "older context".into(),
            openai_encrypted_content: None,
            covers_up_to_turn: 20,
            original_turn_count: 20,
            compacted_count: 100,
        }
        .into(),
    );
    let (limited, _, info) = render_messages_and_images_with_compacted_history(&session, 10);
    assert!(info.unwrap().remaining_messages > 0);
    assert!(!limited.iter().any(|message| message.content == "failure 0"));
    let visible_failure = limited
        .iter()
        .position(|message| message.content == "failure 18")
        .unwrap();
    assert_eq!(limited[visible_failure - 1].content, "turn 18 message 4");
    assert_eq!(limited[visible_failure + 1].content, "turn 19 message 0");
    assert_eq!(limited.last().unwrap().content, "current failure");
    assert_eq!(limited[limited.len() - 2].content, "current wake");

    let (expanded, _, info) =
        render_messages_and_images_with_compacted_history(&session, usize::MAX);
    assert_eq!(info.unwrap().remaining_messages, 0);
    assert_eq!(
        expanded
            .iter()
            .filter(|message| message.role == "error")
            .count(),
        3
    );
    let old_failure = expanded
        .iter()
        .position(|message| message.content == "failure 0")
        .unwrap();
    assert_eq!(expanded[old_failure - 1].content, "turn 0 message 4");
    assert_eq!(expanded[old_failure + 1].content, "turn 1 message 0");
    assert_eq!(session.messages.len(), 101);
}

#[test]
fn test_render_messages_honors_system_display_role_override() {
    let mut session = Session::create_with_id(
        "session_display_role_test".to_string(),
        None,
        Some("display role test".to_string()),
    );

    session.add_message_with_display_role(
        Role::User,
        vec![ContentBlock::Text {
            text: "[Background Task Completed]\nTask: abc123 (bash)".to_string(),
            cache_control: None,
        }],
        Some(StoredDisplayRole::System),
    );

    let rendered = render_messages(&session);
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0].role, "system");
    assert!(rendered[0].content.contains("Background Task Completed"));
}

#[test]
fn legacy_scheduled_task_message_renders_as_system() {
    let mut session = Session::create(None, None);
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "[Scheduled task]\nA scheduled task for this session is now due.\n\nTask: check progress".to_string(),
            cache_control: None,
        }],
    );

    let rendered = render::render_messages(&session);
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0].role, "system");
    assert_eq!(session.visible_conversation_message_count(), 0);
}

#[test]
fn test_render_messages_shows_auto_poke_continuations_as_system_not_user() {
    // Regression: incomplete-todo and private-quality continuations are persisted as
    // Role::User so the model continues the turn, but the live UI hides them.
    // On reload/resume/remote attach the renderer must not resurrect them as
    // the user's last prompt.
    let mut session = Session::create_with_id(
        "session_render_auto_poke_test".to_string(),
        None,
        Some("auto poke render test".to_string()),
    );

    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "please fix the login bug".to_string(),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "Working on it.".to_string(),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: crate::todo::build_auto_poke_message(2),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: crate::todo::TODO_COMPLETION_CONTINUATION_MESSAGE.to_string(),
            cache_control: None,
        }],
    );

    let rendered = render_messages(&session);
    let user_messages: Vec<_> = rendered
        .iter()
        .filter(|message| message.role == "user")
        .collect();
    assert_eq!(
        user_messages.len(),
        1,
        "only the real prompt should render as a user message: {rendered:?}"
    );
    assert_eq!(user_messages[0].content, "please fix the login bug");

    let system_contents: Vec<_> = rendered
        .iter()
        .filter(|message| message.role == "system")
        .map(|message| message.content.as_str())
        .collect();
    assert!(
        system_contents
            .iter()
            .any(|content| content.contains("incomplete todo")),
        "auto-poke continuation should render as system: {rendered:?}"
    );
    assert!(
        system_contents
            .iter()
            .any(|content| content.contains("Double-checking confidence")),
        "quality continuation should render as a short system notice: {rendered:?}"
    );
    // The model-facing instruction text stays out of the transcript.
    assert!(
        !system_contents
            .iter()
            .any(|content| content.contains("Validate the completed result")),
        "quality continuation leaked model-facing instructions: {rendered:?}"
    );
}

#[test]
fn test_render_messages_honors_background_task_display_role_override() {
    let mut session = Session::create_with_id(
        "session_background_task_role_test".to_string(),
        None,
        Some("background task role test".to_string()),
    );

    session.add_message_with_display_role(
            Role::User,
            vec![ContentBlock::Text {
                text: "**Background task** `abc123` · `bash` · ✓ completed · 7.1s · exit 0\n\n_No output captured._\n\n_Full output:_ `bg action=\"output\" task_id=\"abc123\"`".to_string(),
                cache_control: None,
            }],
            Some(StoredDisplayRole::BackgroundTask),
        );

    let rendered = render_messages(&session);
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0].role, "background_task");
    assert!(rendered[0].content.contains("**Background task**"));
}

#[test]
fn test_render_messages_hides_internal_system_reminders() {
    let mut session = Session::create_with_id(
        "session_hidden_system_reminder_test".to_string(),
        None,
        Some("hidden reminder test".to_string()),
    );

    assert!(session.ensure_initial_session_context_message());
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "visible prompt".to_string(),
            cache_control: None,
        }],
    );

    let rendered = render_messages(&session);
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0].role, "user");
    assert_eq!(rendered[0].content, "visible prompt");
}

#[test]
fn fork_notice_is_model_visible_but_hidden_from_transcript() {
    let mut session = Session::create(None, None);
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "original request".to_string(),
            cache_control: None,
        }],
    );

    session.append_fork_notice("session_parent_abc", "otter");

    let notice = session.messages.last().expect("fork notice appended");
    assert_eq!(notice.role, Role::User);
    assert_eq!(notice.display_role, Some(StoredDisplayRole::System));
    let text = notice.content_preview();
    assert!(text.contains("<system-reminder>"));
    assert!(text.contains("forked"));
    assert!(text.contains("session_parent_abc"));
    assert!(text.contains("otter"));

    // Model-visible: included in the provider message list.
    let provider_messages = session.messages_for_provider_uncached();
    assert!(
        provider_messages.iter().any(|message| {
            message.content.iter().any(|block| {
                matches!(
                    block,
                    ContentBlock::Text { text, .. } if text.contains("forked")
                )
            })
        }),
        "fork notice must reach the model"
    );

    // Transcript-hidden: not rendered as a visible user message.
    let (rendered, _) = render_messages_and_images(&session);
    assert!(
        !rendered
            .iter()
            .any(|message| message.role == "user" && message.content.contains("forked")),
        "fork notice must not render as a visible user message"
    );
}
