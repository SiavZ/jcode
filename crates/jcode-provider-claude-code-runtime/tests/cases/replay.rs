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
pub(super) fn sent(fake: &Fake) -> Vec<String> {
    follow_up::sent_prompts(fake)
        .iter()
        .map(|prompt| {
            let prompt: Value = serde_json::from_str(prompt).unwrap();
            prompt["content"][0]["text"].as_str().unwrap().into()
        })
        .collect()
}

/// `text` is all the new input; `history` reached a child before.
pub(super) fn assert_only_input(sent: &str, text: &str, history: &str) {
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

/// After a Stop nothing goes on by itself: a follow-up that still ran, and
/// died after it said something, is reported and not continued.
#[tokio::test]
async fn follow_up_that_dies_after_a_stop_is_not_continued() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (wake, _) = stopped(&provider, "session-fake-stopped-dies", "selfstop dies").await;
    let messages = [
        Message::user("selfstop dies"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&events), "continued", "{events:?}");
    assert_eq!(errors(&events).len(), 1, "{events:?}");
    assert_eq!(sent(&fake), ["selfstop dies"], "{events:?}");
    assert_eq!(fake.launches().len(), 1, "{events:?}");
    provider.shutdown().await;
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

/// A provider on account `a` of two. Another account cannot resume a session.
pub(super) fn two_accounts(fake: &Fake) -> ClaudeCodeProvider {
    ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: "a".into(),
        instances: ["a", "b"]
            .map(|id| ClaudeCodeInstance {
                id: id.into(),
                home: Some(fake.root.join(id).display().to_string()),
                ..Default::default()
            })
            .into(),
        ..fake.settings()
    })
}

fn switch_account(provider: &ClaudeCodeProvider) {
    use_account(provider, "b");
}

pub(super) fn use_account(provider: &ClaudeCodeProvider, id: &str) {
    let pin = Some(AccountPin::new(id, None));
    provider
        .set_account_pin(AccountProviderKind::ClaudeCode, pin)
        .unwrap();
}

/// The fake answers a prompt that starts with `word` as if it were `command`.
pub(super) fn play(fake: &Fake, word: &str, command: &str) {
    std::fs::write(fake.root.join(format!("play-{word}")), command).unwrap();
}

/// The turn ended with one error, which says that the prompt was not read, after
/// the follow-up of the first child was reported once.
pub(super) fn assert_unread(events: &[StreamEvent]) {
    let errors = errors(events);
    assert_eq!(errors.len(), 1, "{events:?}");
    let told = errors[0].0.contains("did not read your last message");
    assert!(told, "{errors:?}");
    assert_eq!(reported(events), 1, "{events:?}");
}

pub(super) fn reported(events: &[StreamEvent]) -> usize {
    let lost = |event: &&StreamEvent| {
        matches!(event,
        StreamEvent::StatusDetail { detail } if detail.contains("was not continued"))
    };
    events.iter().filter(lost).count()
}

/// Claude Code's own follow-up, adopted by its wake, hit the usage limit.
pub(super) async fn limited_follow_up(
    provider: &ClaudeCodeProvider,
    session: &str,
    prompt: &str,
) -> (String, Vec<Message>) {
    let mut messages = vec![Message::user(prompt)];
    let (wake, _) = wake_and_turn(provider, session, &messages).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = run_turn(provider, &messages, None).await;
    assert_eq!(errors(&events).len(), 1, "{events:?}");
    (wake, messages)
}

/// The limit did not finish the follow-up: the next account's session goes on
/// with it, once. `selflimit 0` is a rejection repeated with no limit event.
#[tokio::test]
async fn limited_adopted_follow_up_continues_after_an_account_switch() {
    for (case, prompt) in ["selflimit", "selflimit 0"].into_iter().enumerate() {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let session = format!("session-fake-limited-adopted-{case}");
        let (wake, mut messages) = limited_follow_up(&provider, &session, prompt).await;
        switch_account(&provider);
        if case == 1 {
            // A server failover may also reset the provider session.
            provider.reset_conversation_state().await.unwrap();
        }
        assert!(!provider.is_stale_wake(&wake), "jcode runs its turn again");
        let shown = follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
        assert!(provider.is_stale_wake(&wake), "answered");
        provider.reset_conversation_state().await.unwrap();
        messages.extend([Message::assistant_text(&shown), Message::user("text")]);
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(reported(&events), 0, "{events:?}");
        provider.shutdown().await;
    }
}

/// The same for the prompt that stood in for a lost follow-up. jcode saves the
/// rounds it ran; without them the history is a branch the user left.
#[tokio::test]
async fn limited_continuation_continues_after_an_account_switch() {
    for (command, rewound) in [
        ("limit", false),
        ("limit 0", false),
        ("selfwork 2", false),
        ("selfwork 2", true),
    ] {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let mut messages = vec![Message::user("selfdone")];
        let session = format!("session-fake-limited-continued-{command}-{rewound}");
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        provider.reset_conversation_state().await.unwrap();
        messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
        play(&fake, "This", command);
        let shown = run_turn(&provider, &messages, None).await;
        assert_eq!(errors(&shown).len(), 1, "{shown:?}");
        assert_eq!(sent(&fake).len(), 2);
        std::fs::remove_file(fake.root.join("play-This")).unwrap();
        switch_account(&provider);
        if rewound {
            let events = run_turn(&provider, &messages, None).await;
            assert!(rewind::not_continued(&events), "{events:?}");
            assert_eq!(sent(&fake).len(), 2);
        } else {
            if command == "selfwork 2" {
                messages.extend(history_continuity::saved_round(&shown, ""));
            }
            follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
        }
        provider.shutdown().await;
    }
}

/// On the same child a retry only says to go on, and that finishes it. A child
/// that dies on the retry leaves the follow-up to its resumed session.
#[tokio::test]
async fn limited_follow_up_runs_once_on_its_own_session() {
    for dies in [false, true] {
        let fake = Fake::new();
        let provider = fake.provider();
        let session = format!("session-fake-limited-retry-{dies}");
        let (wake, mut messages) = limited_follow_up(&provider, &session, "selflimit").await;
        if dies {
            play(&fake, "Continue.", "crash");
        }
        let shown = text(&run_turn(&provider, &messages, None).await);
        let sent = sent(&fake);
        assert_eq!(sent[..2], ["selflimit", "Continue."]);
        assert_eq!(sent.len(), 2 + usize::from(dies), "{sent:?}");
        assert_eq!(fake.launches().len(), 1 + usize::from(dies));
        if dies {
            assert!(!sent[2].contains("<previous_conversation>"), "{sent:?}");
            assert!(sent[2].len() > "Continue.".len(), "{sent:?}");
        }
        assert!(provider.is_stale_wake(&wake), "finished");
        provider.reset_conversation_state().await.unwrap();
        messages.extend([Message::assistant_text(&shown), Message::user("text")]);
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(reported(&events), 0, "{events:?}");
        provider.shutdown().await;
    }
}

/// The user stopped the retry after the limit, then the account changed.
#[tokio::test]
async fn stop_after_the_limit_keeps_the_follow_up_dead() {
    for with_prompt in [false, true] {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let session = format!("session-fake-limited-stopped-{with_prompt}");
        let (_, mut messages) = limited_follow_up(&provider, &session, "selflimit").await;
        play(&fake, "Continue.", "slow");
        let stream = provider
            .complete(&messages, &tools(), SYSTEM, None)
            .await
            .unwrap();
        while sent(&fake).len() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(stream);
        switch_account(&provider);
        if with_prompt {
            messages.push(Message::user("text"));
        }
        let events = run_turn(&provider, &messages, None).await;
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(reported(&events), 0, "the user ended it: {events:?}");
        let sent = sent(&fake);
        assert!(!sent.concat().contains("automatic message"), "{sent:?}");
        assert_eq!(sent.len(), 2 + usize::from(with_prompt), "{sent:?}");
        if with_prompt {
            assert_eq!(text(&events), "Hello from fake claude");
            assert_only_input(&sent[2], "text", "selflimit");
        } else {
            assert_eq!(text(&events), "");
        }
        provider.shutdown().await;
    }
}

/// A prompt after the switch runs as the prompt, also one the old account
/// rejected too. The follow-up is reported beside it, one time.
#[tokio::test]
async fn prompt_after_the_switch_reports_the_limited_follow_up_once() {
    for rejected_before in [false, true] {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let session = format!("session-fake-limited-prompt-{rejected_before}");
        let (_, mut messages) = limited_follow_up(&provider, &session, "selflimit").await;
        messages.push(Message::user("text"));
        if rejected_before {
            play(&fake, "text", "limit");
            let events = run_turn(&provider, &messages, None).await;
            assert_eq!(errors(&events).len(), 1, "{events:?}");
            std::fs::remove_file(fake.root.join("play-text")).unwrap();
        }
        switch_account(&provider);
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(text(&events), "Hello from fake claude");
        assert_eq!(reported(&events), 1, "{events:?}");
        let last = sent(&fake).pop().unwrap();
        assert_only_input(&last, "text", "selflimit");
        provider.reset_conversation_state().await.unwrap();
        messages.extend([
            Message::assistant_text(&text(&events)),
            Message::user("text"),
        ]);
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(reported(&events), 0, "{events:?}");
        provider.shutdown().await;
    }
}
