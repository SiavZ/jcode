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
