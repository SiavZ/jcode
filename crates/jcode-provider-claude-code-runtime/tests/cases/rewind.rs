// Purpose: Reset active and stopped sessions and inspect subsequent resume arguments and transcript seeds.
// Invariants: Forget discarded history and resume cursors after rewind.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/rewind.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

async fn collect_with_hint(
    provider: &ClaudeCodeProvider,
    messages: &[Message],
    resume_hint: Option<&str>,
) -> Vec<StreamEvent> {
    let mut stream = provider
        .complete(messages, &tools(), SYSTEM, resume_hint)
        .await
        .unwrap();
    let mut events = Vec::new();
    loop {
        let item = tokio::time::timeout(Duration::from_secs(20), stream.next())
            .await
            .expect("fake CLI turn timed out")
            .expect("fake CLI ended without MessageEnd")
            .unwrap();
        let done = matches!(item, StreamEvent::MessageEnd { .. });
        events.push(item);
        if done {
            return events;
        }
    }
}

fn session_id(events: &[StreamEvent]) -> &str {
    events
        .iter()
        .find_map(|event| match event {
            StreamEvent::SessionId(id) => Some(id.as_str()),
            _ => None,
        })
        .expect("provider must report its child session")
}

#[tokio::test]
async fn rewind_reset_starts_fresh_and_seeds_only_retained_history() {
    let fake = Fake::new();
    let provider = fake.provider();
    let old_history = [
        Message::user("retained question"),
        Message::assistant_text("retained answer"),
        Message::user("REMOVED_FUTURE_SECRET"),
        Message::assistant_text("REMOVED_FUTURE_RESPONSE"),
        Message::user("echo-prompt"),
    ];
    let first = collect_with_hint(&provider, &old_history, None).await;
    assert!(text(&first).contains("REMOVED_FUTURE_SECRET"));
    let old_session = session_id(&first).to_string();
    let model = provider.model();
    let pin = provider.account_pin(AccountProviderKind::ClaudeCode);
    provider.reset_conversation_state().await.unwrap();
    provider.reset_conversation_state().await.unwrap();

    let retained = [
        Message::user("retained question"),
        Message::assistant_text("retained answer"),
        Message::user("echo-prompt"),
    ];
    // An accidentally retained Agent resume hint must not resurrect the old
    // on-disk Claude session after the runtime has been invalidated.
    let next = collect_with_hint(&provider, &retained, Some(&old_session)).await;
    let sent = text(&next);
    assert!(sent.contains("previous_conversation"), "{sent}");
    assert!(sent.contains("retained question"), "{sent}");
    assert!(sent.contains("retained answer"), "{sent}");
    assert!(!sent.contains("REMOVED_FUTURE"), "{sent}");
    assert_ne!(session_id(&next), old_session);
    let launches = fake.launches();
    assert_eq!(launches.len(), 2, "reset must retire the live child");
    let argv = launches[1]["argv"].as_array().unwrap();
    assert!(
        argv.iter()
            .any(|arg| arg.as_str().unwrap().starts_with("--session-id="))
    );
    assert!(
        !argv
            .iter()
            .any(|arg| arg.as_str().unwrap().starts_with("--resume"))
    );
    assert_eq!(provider.model(), model);
    assert_eq!(provider.account_pin(AccountProviderKind::ClaudeCode), pin);

    let mut followup_history = retained.to_vec();
    followup_history.push(Message::assistant_text(&sent));
    followup_history.push(Message::user("echo-prompt"));
    let followup = run_turn(&provider, &followup_history, None).await;
    assert!(!text(&followup).contains("previous_conversation"));
    assert_eq!(fake.launches().len(), 2, "new history must be seeded once");
    provider.shutdown().await;
}

#[tokio::test]
async fn rewind_reset_also_forgets_a_stopped_childs_resume_cursor() {
    let fake = Fake::new();
    let provider = fake.provider();
    let first = run_turn(&provider, &[Message::user("session")], None).await;
    let old_session = session_id(&first).to_string();
    provider.shutdown().await;
    provider.reset_conversation_state().await.unwrap();
    let next = collect_with_hint(&provider, &[Message::user("session")], Some(&old_session)).await;
    assert!(text(&next).starts_with("session:new:"), "{next:?}");
    assert_ne!(session_id(&next), old_session);
    assert_eq!(fake.launches().len(), 2);
    provider.shutdown().await;
}

/// Clear, undo and rewind reset the provider on the wake's own turn, and the
/// history left the branch the lost follow-up belonged to. Nothing continues
/// that branch; the loss is reported as before.
#[tokio::test]
async fn lost_wake_of_a_discarded_branch_is_reported_and_continues_nothing() {
    let left = [
        // Cleared, or rewound to before the prompt that started the work.
        vec![],
        // Another branch.
        vec![Message::user("text"), Message::assistant_text("Hello")],
    ];
    for (case, mut messages) in left.into_iter().enumerate() {
        let fake = Fake::new();
        let provider = fake.provider();
        let session = format!("session-fake-discarded-{case}");
        let wake = wake_after(&provider, &session, "selfdone").await;
        provider.reset_conversation_state().await.unwrap();
        messages.push(Message::user(&wake));
        let events = run_turn(&provider, &messages, None).await;
        assert!(
            errors(&events).iter().any(|(m, _)| m.contains("restarted")),
            "{case}: {events:?}"
        );
        let prompts = follow_up::sent_prompts(&fake);
        assert_eq!(prompts.len(), 1, "{case}: nothing reaches the new session");
        provider.shutdown().await;
    }
}

/// The user rewound and went another way before the lost wake arrived. It is
/// of the branch they left: jcode drops it as stale, and running it anyway
/// sends nothing.
#[tokio::test]
async fn lost_wake_of_a_branch_left_before_it_arrived_is_dropped() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-left", "selfdone").await;
    provider.reset_conversation_state().await.unwrap();
    let mut messages = vec![Message::user("text")];
    let shown = text(&run_turn(&provider, &messages, None).await);
    assert!(provider.is_stale_wake(&wake), "jcode drops it unrun");
    messages.push(Message::assistant_text(&shown));
    messages.push(Message::user(&wake));
    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    let prompts = follow_up::sent_prompts(&fake);
    assert_eq!(prompts.len(), 2, "selfdone and text only: {prompts:?}");
    provider.shutdown().await;
}

/// A wake already shown and a wake nobody knows have nothing to continue,
/// also on the new session a reset leaves.
#[tokio::test]
async fn spent_and_unknown_wakes_after_a_reset_send_nothing() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-spent", "selfdone").await;
    let mut messages = vec![
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let shown = text(&run_turn(&provider, &messages, None).await);
    assert_eq!(shown, "continued");
    provider.reset_conversation_state().await.unwrap();
    messages.push(Message::assistant_text(&shown));
    let unknown = jcode_message_types::PROVIDER_WAKE_MESSAGE;
    let wakes = format!("{wake}\n\n{unknown} (wake 0deadbeef)");
    assert!(provider.is_stale_wake(&wakes), "jcode drops it unrun");
    messages.push(Message::user(&wakes));
    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    let prompts = follow_up::sent_prompts(&fake);
    assert_eq!(prompts.len(), 1, "selfdone only: {prompts:?}");
    provider.shutdown().await;
}

/// A route or account change resets the provider; the next turn is the wake
/// of the child that reset stopped.
#[tokio::test]
async fn wake_after_a_provider_reset_continues_in_a_new_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-reset", "selfdone").await;
    provider.reset_conversation_state().await.unwrap();
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
    assert_eq!(fake.launches().len(), 2);
    assert!(provider.is_stale_wake(&wake), "the wake is spent");
    provider.shutdown().await;
}

/// jcode saved nothing of a turn a limit ended, so the wake follows that
/// turn's prompt directly, here joined to a wake nobody knows. The prompt
/// already ran: it is history for the new session, not input.
#[tokio::test]
async fn lost_wake_after_a_limited_prompt_does_not_run_that_prompt_again() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-coalesced", "limitmid").await;
    provider.reset_conversation_state().await.unwrap();
    let unknown = jcode_message_types::PROVIDER_WAKE_MESSAGE;
    let wakes = format!("{wake}\n\n{unknown} (wake 0deadbeef)");
    let messages = [Message::user("limitmid"), Message::user(&wakes)];
    follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
    assert!(follow_up::sent_prompts(&fake)[1].contains("User: limitmid"));
    provider.shutdown().await;
}

/// A real prompt beside the lost wake runs as itself on the new session.
#[tokio::test]
async fn prompt_beside_a_lost_wake_after_a_reset_runs_alone() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-reset-mixed", "selfdone").await;
    provider.reset_conversation_state().await.unwrap();
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
        Message::user("text"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&events), "Hello from fake claude", "{events:?}");
    assert!(errors(&events).is_empty(), "{events:?}");
    let sent = &follow_up::sent_prompts(&fake)[1];
    assert!(
        !sent.contains("(wake ") && !sent.contains("automatic message"),
        "{sent}"
    );
    provider.shutdown().await;
}

/// The new session already ran a prompt when the wake arrives alone. It
/// still never saw the follow-up, so it is not told a notification is above.
#[tokio::test]
async fn lost_wake_after_a_prompt_on_the_new_session_claims_no_notification() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-reset-late", "selfdone").await;
    provider.reset_conversation_state().await.unwrap();
    let mut messages = vec![
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user("text"),
    ];
    let shown = text(&run_turn(&provider, &messages, None).await);
    messages.push(Message::assistant_text(&shown));
    messages.push(Message::user(&wake));
    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    let sent = &follow_up::sent_prompts(&fake)[2];
    assert!(sent.contains("not a new request from the user"), "{sent}");
    assert!(!sent.contains("notification is above"), "{sent}");
    assert_eq!(fake.launches().len(), 2);
    provider.shutdown().await;
}
