// Purpose: End a follow-up's turn in every way but success, then check it goes on or is reported, once.
// Invariants: Never lose a follow-up without a word and never report or repeat a finished one.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/unfinished.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use replay::{assert_only_input, limited_follow_up, play, reported, sent, two_accounts};
use rewind::{collect_with_hint, session_id};

/// Every notice about a follow-up: continued, not continued or left behind.
fn notices(events: &[StreamEvent]) -> usize {
    let own = |event: &&StreamEvent| {
        matches!(event,
        StreamEvent::StatusDetail { detail } if detail.contains("its own follow-up"))
    };
    events.iter().filter(own).count()
}

fn stop_playing(fake: &Fake, word: &str) {
    std::fs::remove_file(fake.root.join(format!("play-{word}"))).unwrap();
}

/// The retry finishes on the resumed session, which had the follow-up. The
/// next prompt has nothing to report.
#[tokio::test]
async fn follow_up_finished_on_its_resumed_session_is_not_reported() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (_, mut messages) =
        limited_follow_up(&provider, "session-fake-resumed-finish", "selflimit").await;
    messages.push(Message::user("text"));
    play(&fake, "text", "limit");
    run_turn(&provider, &messages, None).await;
    stop_playing(&fake, "text");
    provider.set_reasoning_effort("low").unwrap();
    for _ in 0..2 {
        let events = run_turn(&provider, &messages, None).await;
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(notices(&events), 0, "{events:?}");
        messages.extend([
            Message::assistant_text(&text(&events)),
            Message::user("text"),
        ]);
    }
    assert_eq!(fake.launches().len(), 2);
    provider.shutdown().await;
}

/// The follow-up hit the limit with nobody listening and only prompts showed
/// it, each rejected too, with or without saved rounds. The next account's
/// session runs the newest prompt and the follow-up is reported once.
#[tokio::test]
async fn follow_up_shown_by_rejected_prompts_is_reported_after_a_switch() {
    for (case, rejected) in [vec!["limit"], vec!["authfail"], vec!["selfwork 2", "limit"]]
        .into_iter()
        .enumerate()
    {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let session = format!("session-fake-beside-{case}");
        let mut messages = vec![Message::user("selflimit")];
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
        for command in rejected {
            messages.push(Message::user("text"));
            play(&fake, "text", command);
            let shown = run_turn(&provider, &messages, None).await;
            assert!(!errors(&shown).is_empty(), "{shown:?}");
            if command == "selfwork 2" {
                messages.extend(history_continuity::saved_round(&shown, &text(&shown)));
            }
        }
        stop_playing(&fake, "text");
        replay::use_account(&provider, "b");
        for expected in [1, 0] {
            let events = run_turn(&provider, &messages, None).await;
            assert_eq!(text(&events), "Hello from fake claude", "{case}");
            assert_eq!(reported(&events), expected, "{case}: {events:?}");
            messages.extend([
                Message::assistant_text(&text(&events)),
                Message::user("text"),
            ]);
        }
        provider.shutdown().await;
    }
}

/// Signing in failed where the follow-up went on, so it goes on elsewhere.
#[tokio::test]
async fn continuation_that_could_not_sign_in_continues_on_the_other_account() {
    let fake = Fake::new();
    let provider = two_accounts(&fake);
    let (wake, messages) =
        limited_follow_up(&provider, "session-fake-signed-out", "selflimit").await;
    replay::use_account(&provider, "b");
    play(&fake, "This", "authfail");
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(errors(&events).len(), 1, "{events:?}");
    stop_playing(&fake, "This");
    replay::use_account(&provider, "a");
    assert!(!provider.is_stale_wake(&wake), "jcode runs its turn again");
    follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
    assert!(provider.is_stale_wake(&wake), "finished");
    provider.shutdown().await;
}

/// The child died in the follow-up before any output.
#[tokio::test]
async fn adopted_follow_up_that_dies_silently_goes_on_in_its_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut messages = vec![Message::user("selfexit quiet")];
    let (wake, _) = wake_and_turn(&provider, "session-fake-quiet-exit", &messages).await;
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    let sent = sent(&fake);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[1].contains("its notification is above"), "{sent:?}");
    provider.shutdown().await;
}

/// A follow-up of an earlier daemon is not known here, however it ended there
/// (limited, empty, stopped): its wake is dropped, and reports and runs nothing.
#[tokio::test]
async fn wake_of_an_earlier_daemon_is_stale_and_silent() {
    for (case, command) in ["selflimit", "selfdone quiet", "selfturn"]
        .into_iter()
        .enumerate()
    {
        let fake = Fake::new();
        let provider = fake.provider();
        let session = format!("session-fake-earlier-daemon-{case}");
        let (wake, first, mut messages) = held_follow_up(&provider, &session, command).await;
        messages.push(Message::user(&wake));
        if command == "selfturn" {
            stop_after(&provider, &messages, "continued").await;
        } else {
            run_turn(&provider, &messages, None).await;
        }
        provider.shutdown().await;

        let provider = fake.provider();
        assert!(provider.is_stale_wake(&wake), "{command}");
        messages.push(Message::user("text"));
        let hint = Some(session_id(&first));
        let events = collect_with_hint(&provider, &messages, hint).await;
        assert_eq!(text(&events), "Hello from fake claude", "{command}");
        assert_eq!(notices(&events), 0, "{command}: {events:?}");
        assert_eq!(sent(&fake)[1..], ["text"], "{command}");
        provider.shutdown().await;
    }
}

/// A turn Claude Code started itself after `command`, held or still running.
/// jcode kept the limited follow-up's wait over a daemon restart: the resumed
/// session goes on with it, once.
#[tokio::test]
async fn limited_follow_up_goes_on_after_a_daemon_restart() {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = "session-fake-limit-restart";
    let (wake, first, mut messages) = held_follow_up(&provider, session, "selflimit").await;
    messages.push(Message::user(&wake));
    run_turn(&provider, &messages, None).await;
    provider.shutdown().await;

    let provider = fake.provider();
    provider.take_back_wake(&wake);
    assert!(!provider.is_stale_wake(&wake));
    let hint = Some(session_id(&first));
    let events = collect_with_hint(&provider, &messages, hint).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    let sent = sent(&fake);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[1].contains("its notification is above"), "{sent:?}");
    assert!(provider.is_stale_wake(&wake), "answered");
    provider.shutdown().await;
}

async fn held_follow_up(
    provider: &ClaudeCodeProvider,
    session: &str,
    command: &str,
) -> (String, Vec<StreamEvent>, Vec<Message>) {
    let mut messages = vec![Message::user(command)];
    let (wake, first) = wake_and_turn(provider, session, &messages).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    messages.push(Message::assistant_text("started"));
    (wake, first, messages)
}

/// Run the newest prompt and press Stop once `shown` is on the screen.
async fn stop_after(provider: &ClaudeCodeProvider, messages: &[Message], shown: &str) {
    let mut stream = provider
        .complete(messages, &tools(), SYSTEM, None)
        .await
        .unwrap();
    let mut events = Vec::new();
    while !text(&events).contains(shown) {
        events.push(stream.next().await.expect("shown").unwrap());
    }
    drop(stream);
    tokio::time::sleep(Duration::from_millis(300)).await;
}

/// The follow-up reached its own end, with or without output. Whatever then
/// becomes of the prompt that showed it, the next account has nothing to report.
#[tokio::test]
async fn follow_up_that_reached_its_own_end_is_never_reported() {
    for (case, (command, with_wake, prompt)) in [
        ("selfdone", false, Some("limit")),
        ("selfdone", true, Some("limit")),
        ("selfdone", false, Some("authfail")),
        ("selfdone quiet", false, Some("limit")),
        ("selfdone quiet", true, None),
    ]
    .into_iter()
    .enumerate()
    {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let session = format!("session-fake-own-end-{case}");
        let (wake, _, mut messages) = held_follow_up(&provider, &session, command).await;
        if with_wake {
            messages.push(Message::user(&wake));
        }
        if let Some(prompt) = prompt {
            messages.push(Message::user("text"));
            play(&fake, "text", prompt);
        }
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(errors(&events).len(), usize::from(prompt.is_some()));
        assert_eq!(text(&events).contains("continued"), command == "selfdone");
        if prompt.is_some() {
            stop_playing(&fake, "text");
        }
        replay::use_account(&provider, "b");
        messages.push(Message::user("text"));
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(text(&events), "Hello from fake claude", "{case}");
        assert_eq!(notices(&events), 0, "{case}: {events:?}");
        provider.shutdown().await;
    }
}

/// A Stop ends the follow-up the stopped turn showed, and one a limit cut off
/// before. jcode saved no text of that turn, so the next prompt starts a new
/// session, also on another account.
#[tokio::test]
async fn follow_up_the_user_stopped_is_never_reported() {
    for (case, (command, stopped, shown, switch)) in [
        ("selfdone", "slow", "continued", false),
        ("selfdone", "slow", "continued", true),
        ("selflimit", "queuedcancel", "follow-up", false),
    ]
    .into_iter()
    .enumerate()
    {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let session = format!("session-fake-user-stop-{case}");
        let (wake, _, mut messages) = held_follow_up(&provider, &session, command).await;
        if command == "selflimit" {
            messages.push(Message::user(&wake));
            run_turn(&provider, &messages, None).await;
        }
        messages.push(Message::user(stopped));
        stop_after(&provider, &messages, shown).await;
        if switch {
            replay::use_account(&provider, "b");
        }
        messages.push(Message::user("text"));
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(text(&events), "Hello from fake claude", "{case}");
        assert_eq!(notices(&events), 0, "{case}: {events:?}");
        provider.shutdown().await;
    }
}

/// The user saw the limit, then cleared, edited or rewound to before the
/// follow-up. They left it on purpose, so nothing is reported.
#[tokio::test]
async fn limited_follow_up_of_a_branch_the_user_left_is_not_reported() {
    for case in ["clear", "replace without a reset", "edit", "rewind"] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = vec![Message::user("text")];
        let first = run_turn(&provider, &messages, None).await;
        messages.extend([
            Message::assistant_text(&text(&first)),
            Message::user("selflimit"),
        ]);
        let session = format!("session-fake-left-{case}");
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(errors(&events).len(), 1, "{case}: {events:?}");
        match case {
            "edit" => messages = vec![Message::user("text edited")],
            "rewind" => messages.splice(2.., [Message::user("text")]).for_each(drop),
            _ => messages = vec![Message::user("text")],
        }
        if case != "replace without a reset" {
            provider.reset_conversation_state().await.unwrap();
        }
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(text(&events), "Hello from fake claude", "{case}");
        assert_eq!(notices(&events), 0, "{case}: {events:?}");
        provider.shutdown().await;
    }
}

/// Accepted limit, kept as the record: a history another provider compacted
/// looks like one the user edited, so a limited follow-up is dropped in
/// silence. The user saw its limit error. (jcode does not compact a history
/// while Claude Code runs it.)
#[tokio::test]
async fn limited_follow_up_before_a_compaction_is_dropped_silently() {
    let fake = Fake::new();
    let provider = two_accounts(&fake);
    let (_, limited) = limited_follow_up(&provider, "session-fake-compacted", "selflimit").await;
    let summary = "## Previous Conversation Summary\n\nearlier work\n\n---\n\n";
    let mut messages = vec![Message::user(summary)];
    messages.extend_from_slice(&limited[1..]);
    messages.push(Message::user("text"));
    replay::use_account(&provider, "b");
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(notices(&events), 0, "{events:?}");
    provider.shutdown().await;
}

/// The first follow-up ends well, the next one dies with the child. Only the
/// newest end counts, so it is not over: the wake still in jcode's queue goes on
/// with it on the next account, once. Also when it only starts after the next
/// prompt was sent (`late`).
#[tokio::test]
async fn follow_up_that_dies_after_a_finished_one_goes_on_with_the_queued_wake() {
    for command in [
        "selfexit twice quiet",
        "selfexit twice",
        "selfexit twice quiet late",
        "selfexit twice late",
    ] {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let mut messages = vec![Message::user(command)];
        let session = format!("session-fake-{command}");
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        messages.extend([Message::assistant_text("started"), Message::user("text")]);
        play(&fake, "text", "limit");
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(errors(&events).len(), 1, "{command}: {events:?}");
        stop_playing(&fake, "text");
        replay::use_account(&provider, "b");
        assert_eq!(sent(&fake), [command, "text", "text"], "{command}");
        messages.push(Message::user("text"));
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(text(&events), "Hello from fake claude", "{command}");
        assert_eq!(notices(&events), 0, "{command}: {events:?}");
        assert!(!provider.is_stale_wake(&wake), "{command}: lost");
        messages.extend([
            Message::assistant_text(&text(&events)),
            Message::user(&wake),
        ]);
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(notices(&events), 1, "{command}: {events:?}");
        assert!(errors(&events).is_empty(), "{command}: {events:?}");
        let prompts = sent(&fake);
        assert_eq!(prompts.len(), 5, "{command}: {prompts:?}");
        assert!(prompts[4].contains("was replaced by this new one"));
        assert!(provider.is_stale_wake(&wake), "{command}: goes on once");
        provider.shutdown().await;
    }
}

/// The transcript is text only, so unanswered images right before the newest
/// prompt are still input after a daemon restart. A text prompt never is: one
/// after an image takes the image out of the input too (accepted limit).
#[tokio::test]
async fn unanswered_image_is_input_after_a_restart_but_a_stopped_text_never_is() {
    for (earlier, images) in [
        (vec!["image", "stopped"], 0),
        (vec!["stopped", "image"], 1),
        (vec!["image", "image"], 2),
        (vec!["image", "stopped", "image"], 1),
    ] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = vec![Message::user("text")];
        let first = run_turn(&provider, &messages, None).await;
        provider.shutdown().await;
        messages.push(Message::assistant_text(&text(&first)));
        messages.extend(earlier.iter().map(|&prompt| {
            let mut message = Message::user(prompt);
            if prompt == "image" {
                message.content = vec![jcode_message_types::ContentBlock::Image {
                    media_type: "image/png".into(),
                    data: "AAAA".into(),
                }]
                .into();
            }
            message
        }));
        messages.push(Message::user("text about it"));
        let provider = fake.provider();
        let events = collect_with_hint(&provider, &messages, Some(session_id(&first))).await;
        assert!(errors(&events).is_empty(), "{events:?}");
        let inputs = fake.inputs();
        let is_prompt = |line: &&Value| line["message"]["type"] == "user";
        let last = inputs.iter().rfind(is_prompt).unwrap().to_string();
        assert_eq!(
            last.matches("image/png").count(),
            images,
            "{earlier:?}: {last}"
        );
        let input = last.rsplit("</previous_conversation>").next().unwrap();
        assert!(input.contains("text about it"), "{earlier:?}: {last}");
        assert!(!input.contains("stopped"), "{earlier:?}: {last}");
        provider.shutdown().await;
    }
}

/// A prompt the user stopped before the daemon restarted is not run beside
/// the next one: the resumed session has it, a new one gets it as history.
#[tokio::test]
async fn stopped_prompt_is_not_new_input_after_a_daemon_restart() {
    for resumes in [true, false] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = vec![Message::user("slow")];
        let mut stream = provider
            .complete(&messages, &tools(), SYSTEM, None)
            .await
            .unwrap();
        let mut events = Vec::new();
        while !matches!(events.last(), Some(StreamEvent::SessionId(_))) {
            events.push(stream.next().await.expect("the turn starts").unwrap());
        }
        while sent(&fake).is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(stream);
        provider.shutdown().await;
        if !resumes {
            std::fs::remove_file(fake.root.join("sessions.json")).unwrap();
        }

        let provider = fake.provider();
        messages.push(Message::user("text"));
        let hint = session_id(&events);
        let events = collect_with_hint(&provider, &messages, Some(hint)).await;
        assert_eq!(text(&events), "Hello from fake claude", "{resumes}");
        let sent = sent(&fake);
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_only_input(&sent[1], "text", "slow");
        provider.shutdown().await;
    }
}
