// Purpose: Let the child die before it answers a prompt, then check what the next child is asked and which session is stored.
// Invariants: Only a prompt the CLI never started is sent again. One that may have run is context, never new input.
use super::*;
use replay::{assert_only_input, play, sent};

/// What jcode says after such a crash instead of the prompt.
const GO_ON: &str = "Claude Code exited while it worked on the last request above";

/// The new input of a prompt, without the transcript before it.
fn input(sent: &str) -> &str {
    sent.rsplit("</previous_conversation>").next().unwrap()
}

/// One answered `first` prompt.
async fn answered(provider: &ClaudeCodeProvider, first: &str) -> Vec<Message> {
    let events = run_turn(provider, &[Message::user(first)], None).await;
    vec![
        Message::user(first),
        Message::assistant_text(&text(&events)),
    ]
}

/// The Claude session `launch` opened, and whether it resumed it.
fn session(launch: &Value) -> (String, bool) {
    let argv = launch["argv"].as_array().unwrap();
    let find = |flag: &str| {
        let mut args = argv.iter().filter_map(Value::as_str);
        args.find_map(|arg| arg.strip_prefix(flag))
            .map(str::to_string)
    };
    match find("--resume=") {
        Some(id) => (id, true),
        None => (find("--session-id=").unwrap(), false),
    }
}

/// The session id a client has stored after `events`, without its account.
fn stored(events: &[StreamEvent]) -> String {
    let mut ids = events.iter().filter_map(|event| match event {
        StreamEvent::SessionId(id) => Some(id.split_once('@').unwrap().0.to_string()),
        _ => None,
    });
    ids.next_back().expect("a session id")
}

/// The CLI started the prompt, or may have, and died without a word. It may
/// have acted, so the resumed session is told to check and go on. The prompt is
/// only named, because the CLI may have died before it stored it.
#[tokio::test]
async fn a_prompt_that_may_have_run_is_not_sent_again() {
    for command in ["crash", "crash queued started"] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = answered(&provider, "text").await;
        play(&fake, "This", "acked");
        messages.push(Message::user(command));
        let events = run_turn(&provider, &messages, None).await;
        let prompts = sent(&fake);
        assert_eq!(prompts.len(), 3, "{prompts:?}");
        assert_eq!(prompts[1], command);
        assert!(input(&prompts[2]).contains(GO_ON), "{prompts:?}");
        assert!(!input(&prompts[2]).contains("crash"), "{prompts:?}");
        let context = format!("User: {command}\n");
        assert!(prompts[2].contains(&context), "{prompts:?}");
        assert_eq!(text(&events), "answer", "{events:?}");
        assert!(errors(&events).is_empty(), "{events:?}");
        let launches = fake.launches();
        assert_eq!(launches.len(), 2);
        assert_eq!(session(&launches[1]), (session(&launches[0]).0, true));
        // It is answered, so the next prompt carries nothing of it.
        messages.extend([Message::assistant_text("answer"), Message::user("session")]);
        run_turn(&provider, &messages, None).await;
        assert_eq!(sent(&fake)[3..], ["session"]);
        provider.shutdown().await;
    }
}

/// The real CLI stores a session some time after it starts its first prompt, so
/// one that died before that cannot be resumed. The new session is given the
/// prompt as context too, and not as input.
#[tokio::test]
async fn a_first_prompt_that_may_have_run_is_only_named_to_a_new_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    play(&fake, "This", "acked");
    let command = "crash queued started forget";
    let events = run_turn(&provider, &[Message::user(command)], None).await;
    let prompts = sent(&fake);
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(input(&prompts[1]).contains(GO_ON), "{prompts:?}");
    assert!(!input(&prompts[1]).contains("crash"), "{prompts:?}");
    let context = format!("User: {command}\n");
    assert!(prompts[1].contains(&context), "{prompts:?}");
    assert_eq!(text(&events), "answer", "{events:?}");
    assert!(errors(&events).is_empty(), "{events:?}");
    let (id, resumed) = session(fake.launches().last().unwrap());
    assert_eq!((stored(&events), resumed), (id, false));
    provider.shutdown().await;
}

/// The CLI says when it starts a prompt. One it had only queued, or not named
/// though it names them, ran nowhere: the resumed session gets it, once.
#[tokio::test]
async fn a_prompt_the_cli_never_started_is_sent_again() {
    for (first, command) in [("text", "crash queued"), ("acked", "crash")] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = answered(&provider, first).await;
        messages.push(Message::user(command));
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(text(&events), "recovered after crash", "{events:?}");
        assert_eq!(sent(&fake), [first, command, command]);
        assert_eq!(fake.launches().len(), 2);
        provider.shutdown().await;
    }
}

/// Nothing goes on by itself when the CLI had asked for a tool, nor for a prompt
/// a transcript cannot carry (an image, a command of the CLI). The exit is
/// reported, and the next prompt names the one that is left.
#[tokio::test]
async fn a_silent_crash_is_reported_when_going_on_is_not_safe() {
    let image = vec![("image/png".into(), "aGk=".into())];
    for prompt in [
        Message::user("crash started asks"),
        Message::user_with_images("crash started", image),
        Message::user("/compact"),
    ] {
        let fake = Fake::new();
        let provider = fake.provider();
        std::fs::create_dir(fake.root.join("play-")).unwrap();
        play(&fake, "/compact", "crash started");
        let mut messages = answered(&provider, "text").await;
        messages.push(prompt.clone());
        let events = run_turn(&provider, &messages, None).await;
        let errors = errors(&events);
        assert_eq!(errors.len(), 1, "{prompt:?}: {events:?}");
        assert!(errors[0].0.contains("exited unexpectedly"), "{errors:?}");
        assert_eq!(follow_up::sent_prompts(&fake).len(), 2, "{prompt:?}");
        assert_eq!(fake.launches().len(), 1, "{prompt:?}");
        messages.push(Message::user("session"));
        run_turn(&provider, &messages, None).await;
        let last = follow_up::sent_prompts(&fake).pop().unwrap();
        let last: Value = serde_json::from_str(&last).unwrap();
        let named = prompt.content.iter().find_map(|block| match block {
            jcode_message_types::ContentBlock::Text { text, .. } => Some(text.clone()),
            _ => None,
        });
        let last = last["content"][0]["text"].as_str().unwrap();
        assert_only_input(last, "session", &named.unwrap());
        provider.shutdown().await;
    }
}

/// The session that went on hits a usage limit. The request sent again after the
/// reset still asks it to go on and does not bring the prompt back.
#[tokio::test]
async fn a_limit_after_a_crash_does_not_bring_the_prompt_back() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut messages = answered(&provider, "text").await;
    messages.push(Message::user("crash started"));
    play(&fake, "This", "limit");
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(errors(&events).len(), 1, "{events:?}");
    play(&fake, "This", "acked");
    let events = run_turn(&provider, &messages, None).await;
    let prompts = sent(&fake);
    assert_eq!(prompts.len(), 4, "{prompts:?}");
    for prompt in &prompts[2..] {
        assert!(input(prompt).contains(GO_ON), "{prompts:?}");
    }
    assert_eq!(text(&events), "answer", "{events:?}");
    provider.shutdown().await;
}

/// The dead child's session cannot be resumed, so a new one goes on. That one is
/// stored: a restarted daemon resumes it and not the session that was left.
#[tokio::test]
async fn the_session_that_went_on_is_the_one_stored() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut messages = answered(&provider, "text").await;
    messages.push(Message::user("crash queued forget"));
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&events), "recovered after crash", "{events:?}");
    let launches = fake.launches();
    let (id, resumed) = session(launches.last().unwrap());
    assert_eq!((launches.len(), resumed), (3, false));
    assert_ne!(id, session(&launches[0]).0);
    let kept = stored(&events);
    assert_eq!(kept, id, "the stored id names the session that was left");
    provider.shutdown().await;

    let provider = fake.provider();
    messages.extend([
        Message::assistant_text(&text(&events)),
        Message::user("session"),
    ]);
    let events = rewind::collect_with_hint(&provider, &messages, Some(&kept)).await;
    assert_eq!(text(&events), format!("session:resume:{id}"));
    provider.shutdown().await;
}

/// The session asked to go on with its own follow-up died and cannot be resumed.
/// The new one lacks the notification, so it is not told that it has it.
#[tokio::test]
async fn a_new_session_is_not_told_that_it_has_the_notification() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-replaced-asked", "selfdone").await;
    provider.shutdown().await;
    play(&fake, "A", "crash forget");
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    let prompts = sent(&fake);
    assert_eq!(prompts.len(), 3, "{prompts:?}");
    assert!(prompts[1].contains("its notification is above"));
    assert!(
        !prompts[2].contains("its notification is above"),
        "{prompts:?}"
    );
    assert!(prompts[2].contains("was replaced by this new one"));
    assert!(prompts[2].contains("User: selfdone\n"), "{prompts:?}");
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(provider.is_stale_wake(&wake), "continued once");
    provider.shutdown().await;
}
