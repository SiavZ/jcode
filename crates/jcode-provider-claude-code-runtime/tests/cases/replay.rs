// Purpose: Stop, limit and rewind turns, then inspect which prompts and lost wakes reach the next child.
// Invariants: Send a prompt that already ran only as transcript and never repeat saved tool rounds.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/replay.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// └── external: tokio [test]
use super::*;

/// The text of every prompt the CLI read.
fn sent(fake: &Fake) -> Vec<String> {
    follow_up::sent_prompts(fake)
        .iter()
        .map(|prompt| {
            let prompt: Value = serde_json::from_str(prompt).unwrap();
            prompt["content"][0]["text"].as_str().unwrap().into()
        })
        .collect()
}

/// `text` is all the new input; `history` reached a child before.
fn assert_only_input(sent: &str, text: &str, history: &str) {
    let end = format!("</previous_conversation>\n\n{text}");
    assert!(sent.ends_with(&end), "{sent}");
    assert!(sent.contains(&format!("User: {history}\n")), "{sent}");
}

/// Run `prompt` and stop it, like Esc does, at its reply text or at the call
/// it leaves open. Returns the wake of the turn the CLI then starts itself.
async fn stopped(
    provider: &ClaudeCodeProvider,
    session: &str,
    prompt: &str,
) -> (String, Vec<StreamEvent>) {
    provider.bind_session(session);
    let mut bus = jcode_base::bus::Bus::global().subscribe();
    let mut stream = provider
        .complete(&[Message::user(prompt)], &tools(), SYSTEM, None)
        .await
        .unwrap();
    let mut shown = Vec::new();
    loop {
        let event = stream.next().await.expect("the turn is running").unwrap();
        let stop = match &event {
            StreamEvent::TextDelta(_) => true,
            StreamEvent::ToolUseStart { id, .. } => id == "toolu_open",
            _ => false,
        };
        if stop {
            break;
        }
        shown.push(event);
    }
    drop(stream);
    (next_wake(&mut bus, session).await, shown)
}

/// jcode saves nothing of a reply stopped while it streams. The prompt still
/// ran: the next turn, a wake or a new prompt, does not send it again, nor
/// does a retry of that new prompt.
async fn stopped_prompt_is_not_sent_again(with_wake: bool) {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = format!("session-fake-stopped-text-{with_wake}");
    let (wake, _) = stopped(&provider, &session, "selfstop").await;
    let mut messages = vec![Message::user("selfstop")];
    if with_wake {
        messages.push(Message::user(&wake));
        let events = run_turn(&provider, &messages, None).await;
        assert!(rewind::not_continued(&events), "{events:?}");
        assert_eq!(sent(&fake), ["selfstop"], "the wake sends nothing");
    }
    messages.push(Message::user("limit"));
    // The second time is a retry: nothing of the limited prompt was saved.
    for count in [2, 3] {
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(errors(&events).len(), 1, "{events:?}");
        let sent = sent(&fake);
        assert_eq!(sent.len(), count, "{sent:?}");
        assert_only_input(&sent[count - 1], "limit", "selfstop");
        provider.reset_conversation_state().await.unwrap();
    }
    provider.shutdown().await;
}

#[tokio::test]
async fn stopped_prompt_is_not_new_input_beside_its_own_wake() {
    stopped_prompt_is_not_sent_again(true).await;
}

#[tokio::test]
async fn stopped_prompt_is_not_new_input_beside_the_next_prompt() {
    stopped_prompt_is_not_sent_again(false).await;
}

/// A turn of tool rounds alone has the same (empty) text with and without
/// them. Rewound to its prompt it is a branch the user left.
#[tokio::test]
async fn lost_wake_of_a_textless_turn_needs_every_saved_round() {
    for rewound in [false, true] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = vec![Message::user("selfwork 2")];
        let session = format!("session-fake-textless-{rewound}");
        let (wake, shown) = wake_and_turn(&provider, &session, &messages).await;
        provider.reset_conversation_state().await.unwrap();
        if rewound {
            messages.push(Message::user(&wake));
            let events = run_turn(&provider, &messages, None).await;
            assert!(rewind::not_continued(&events), "{events:?}");
            assert_eq!(sent(&fake), ["selfwork 2"]);
        } else {
            messages.extend(history_continuity::saved_round(&shown, ""));
            messages.push(Message::user(&wake));
            follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
        }
        provider.shutdown().await;
    }
}

/// A stop holds for the wake of the stopped work, before and after another
/// prompt ran. A wake that prompt's own turn issues is continued.
#[tokio::test]
async fn stop_is_permanent_for_the_wakes_before_it() {
    for prompt_between in [false, true] {
        let fake = Fake::new();
        let provider = fake.provider();
        let session = format!("session-fake-stopped-tool-{prompt_between}");
        let (old, shown) = stopped(&provider, &session, "selfopen 1").await;
        let mut messages = vec![Message::user("selfopen 1")];
        messages.extend(history_continuity::saved_round(&shown, ""));
        provider.reset_conversation_state().await.unwrap();
        if !prompt_between {
            messages.push(Message::user(&old));
            let events = run_turn(&provider, &messages, None).await;
            assert!(rewind::not_continued(&events), "{events:?}");
            assert_eq!(sent(&fake).len(), 1);
            provider.shutdown().await;
            continue;
        }
        messages.push(Message::user("text"));
        let shown = text(&run_turn(&provider, &messages, None).await);
        assert!(provider.is_stale_wake(&old), "jcode drops it unrun");
        messages.push(Message::assistant_text(&shown));
        messages.push(Message::user(&old));
        let events = run_turn(&provider, &messages, None).await;
        assert!(text(&events).is_empty(), "{events:?}");
        assert_eq!(sent(&fake).len(), 2, "stopped work is not continued");

        messages.push(Message::user("selfdone"));
        let (new, _) = wake_and_turn(&provider, &session, &messages).await;
        provider.reset_conversation_state().await.unwrap();
        messages.push(Message::assistant_text("started"));
        messages.push(Message::user(&new));
        follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
        provider.shutdown().await;
    }
}

/// The same messages run again on a new session. With rounds saved, that
/// session continues from them; with nothing saved the prompt is resent.
#[tokio::test]
async fn retry_on_a_new_session_never_repeats_saved_rounds() {
    for saved in [true, false] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = vec![Message::user("selfwork 2")];
        let shown = run_turn(&provider, &messages, None).await;
        if saved {
            messages.extend(history_continuity::saved_round(&shown, ""));
        }
        provider.reset_conversation_state().await.unwrap();
        let events = run_turn(&provider, &messages, None).await;
        let again = events
            .iter()
            .any(|event| matches!(event, StreamEvent::ToolResult { .. }));
        assert_eq!(again, !saved, "{events:?}");
        let sent = sent(&fake);
        assert_eq!(sent.len(), 2, "{sent:?}");
        if saved {
            let (history, input) = sent[1].split_once("</previous_conversation>").unwrap();
            assert!(history.contains("User: selfwork 2\n"), "{history}");
            assert!(input.contains("not a new request from the user"), "{input}");
            assert!(!input.contains("selfwork"), "{input}");
        } else {
            assert_eq!(sent[1], "selfwork 2");
        }
        provider.shutdown().await;
    }
}
