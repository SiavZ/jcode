// Purpose: Time out `initialize` on the resume launch and its fallback, then check what the CLI read and what still runs.
// Invariants: A launch hangs only after it read `initialize`; the 60 s limits pass on tokio's clock, all process I/O in real time.
use super::*;

#[path = "unread.rs"]
mod unread;

const LATE: &str = "Claude Code did not answer a control request in time";

/// The next `launches` launches read `initialize` and never answer it.
fn hang(fake: &Fake, launches: usize, helper: bool) {
    let mode = format!("{launches}{}", if helper { " helper" } else { "" });
    std::fs::write(fake.root.join("hang-initialize"), mode).unwrap();
}

fn pids(fake: &Fake, file: &str) -> Vec<String> {
    let pids = std::fs::read_to_string(fake.root.join(file)).unwrap_or_default();
    pids.lines().map(str::to_string).collect()
}

/// Process state as `ps` shows it; empty when there is no such process.
fn process_state(pid: &str) -> String {
    let ps = jcode_env::command("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    String::from_utf8_lossy(&ps.stdout).trim().to_string()
}

/// What is left of `pids` after up to five seconds.
async fn left_running(pids: &[String]) -> Vec<String> {
    let mut left = pids.to_vec();
    for _ in 0..50 {
        left.retain(|pid| !process_state(pid).is_empty());
        if left.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    left
}

async fn hung(fake: &Fake, nth: usize) {
    let started = std::time::Instant::now();
    while pids(fake, "hung").len() < nth {
        assert!(started.elapsed() < Duration::from_secs(90), "launch {nth}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Pass the 60 s limit of the `nth` hung launch.
async fn time_out(fake: &Fake, nth: usize) {
    hung(fake, nth).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::time::resume();
}

/// Launches of one request that has sent nothing: three of its session, then
/// one of a new session.
const ALL: usize = 4;

/// One request whose first `launches` launches time out, to the end of its stream.
async fn late_turn(
    fake: &Fake,
    provider: &ClaudeCodeProvider,
    messages: &[Message],
    stored: Option<&str>,
    launches: usize,
) -> Vec<StreamEvent> {
    hang(fake, launches, false);
    let stream = provider
        .complete(messages, &tools(), SYSTEM, stored)
        .await
        .unwrap();
    let every = async {
        for nth in 1..=launches {
            time_out(fake, nth).await;
        }
    };
    let (events, ()) = tokio::join!(stream.map(Result::unwrap).collect(), every);
    events
}

/// How often the user was told that the CLI is started again.
fn restarts(events: &[StreamEvent]) -> usize {
    let again = |event: &&StreamEvent| {
        matches!(event,
        StreamEvent::StatusDetail { detail } if detail.contains("starting it again"))
    };
    events.iter().filter(again).count()
}

fn resumes(launch: &Value) -> bool {
    let argv = launch["argv"].as_array().unwrap();
    argv.iter()
        .any(|arg| arg.as_str().unwrap().starts_with("--resume="))
}

/// A session with one answered prompt, whose child is gone.
async fn idle(fake: &Fake, provider: &ClaudeCodeProvider) -> (Vec<Message>, String) {
    let first = run_turn(provider, &[Message::user("text")], None).await;
    let stored = first.iter().find_map(|event| match event {
        StreamEvent::SessionId(id) => Some(id.clone()),
        _ => None,
    });
    provider.shutdown().await;
    assert_eq!(fake.launches().len(), 1);
    let answered = Message::assistant_text(&text(&first));
    (vec![Message::user("text"), answered], stored.unwrap())
}

/// Two launches read no prompt, so the third gets it: the same Claude session,
/// once, and no error.
#[tokio::test]
async fn a_prompt_no_launch_read_goes_to_its_session_once() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (mut messages, stored) = idle(&fake, &provider).await;
    messages.push(Message::user("session"));
    let events = late_turn(&fake, &provider, &messages, None, 2).await;
    let id = stored.split_once('@').unwrap().0;
    assert_eq!(text(&events), format!("session:resume:{id}"), "{events:?}");
    assert!(errors(&events).is_empty(), "{events:?}");
    assert_eq!(restarts(&events), 2, "{events:?}");
    assert_eq!(replay::sent(&fake), ["text", "session"], "delivered once");
    assert_eq!(fake.launches().len(), 4);
    assert_eq!(left_running(&pids(&fake, "hung")).await, [""; 0]);
    provider.shutdown().await;
}

/// A CLI that does not even read its input cannot take a long system prompt in:
/// the write of `initialize` blocks. It counts into the same limit.
#[tokio::test]
async fn a_launch_that_reads_nothing_is_timed_out_too() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (mut messages, stored) = idle(&fake, &provider).await;
    messages.push(Message::user("session"));
    std::fs::write(fake.root.join("hang-initialize"), "2 deaf").unwrap();
    let system = "Long instructions. ".repeat(100_000);
    let stream = provider
        .complete(&messages, &tools(), &system, None)
        .await
        .unwrap();
    let both = async {
        time_out(&fake, 1).await;
        time_out(&fake, 2).await;
    };
    let (events, ()): (Vec<_>, ()) = tokio::join!(stream.map(Result::unwrap).collect(), both);
    let id = stored.split_once('@').unwrap().0;
    assert_eq!(text(&events), format!("session:resume:{id}"), "{events:?}");
    assert_eq!(restarts(&events), 2, "{events:?}");
    assert_eq!(replay::sent(&fake), ["text", "session"], "delivered once");
    assert_eq!(left_running(&pids(&fake, "hung")).await, [""; 0]);
    provider.shutdown().await;
}

/// A CLI that never answers ends the request with one bare error after a
/// bounded number of launches. None read the prompt, all are gone, and the same
/// request sent again goes to the same Claude session once.
#[tokio::test]
async fn timed_out_launches_read_no_prompt_and_are_gone() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (mut messages, stored) = idle(&fake, &provider).await;
    messages.push(Message::user("session"));
    let events = late_turn(&fake, &provider, &messages, None, ALL).await;
    assert_eq!(errors(&events), [(LATE.to_string(), None)], "{events:?}");
    assert_eq!(events.len(), 1 + restarts(&events), "{events:?}");
    let launches = fake.launches();
    assert_eq!(launches.len(), 1 + ALL);
    let resumed: Vec<bool> = launches.iter().map(resumes).collect();
    assert_eq!(resumed, [false, true, true, true, false]);
    assert_eq!(replay::sent(&fake), ["text"], "no prompt was written");
    assert_eq!(left_running(&pids(&fake, "hung")).await, [""; 0]);

    let events = run_turn(&provider, &messages, None).await;
    let id = stored.split_once('@').unwrap().0;
    assert_eq!(text(&events), format!("session:resume:{id}"), "{events:?}");
    assert_eq!(replay::sent(&fake), ["text", "session"], "delivered once");
    provider.shutdown().await;
}

/// The child dies in its own follow-up before a word of it, and the launches
/// that should go on time out. This request wrote nothing, so the third gets
/// the continuation, once. No second wake asks for it again.
#[tokio::test]
async fn a_follow_up_goes_on_after_timed_out_launches() {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = "session-fake-late-quiet";
    let mut messages = vec![Message::user("selfexit quiet")];
    let mut bus = jcode_base::bus::Bus::global().subscribe();
    let (wake, _) = wake_and_turn(&provider, session, &messages).await;
    assert_eq!(next_wake(&mut bus, session).await, wake);
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = late_turn(&fake, &provider, &messages, None, 2).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    let sent = replay::sent(&fake);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[1].contains("its notification is above"), "{sent:?}");
    assert!(provider.is_stale_wake(&wake), "it would run again");
    let second = tokio::time::timeout(Duration::from_secs(2), next_wake(&mut bus, session));
    assert!(second.await.is_err(), "woken again");
    provider.shutdown().await;
}

/// No launch answers the wake of a follow-up Claude Code held itself: it stays
/// known, and the same request sent again continues it once.
#[tokio::test]
async fn timed_out_launches_keep_a_lost_wake() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-late-wake", "selfdone").await;
    provider.shutdown().await;
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = late_turn(&fake, &provider, &messages, None, ALL).await;
    assert_eq!(errors(&events), [(LATE.to_string(), None)], "{events:?}");
    assert_eq!(replay::sent(&fake), ["selfdone"]);
    assert!(!provider.is_stale_wake(&wake), "jcode would run it again");

    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    let sent = replay::sent(&fake);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[1].contains("its notification is above"), "{sent:?}");
    assert!(provider.is_stale_wake(&wake), "continued once");
    provider.shutdown().await;
}

/// The first request after a daemon restart names the stored session. Its
/// launches timing out must not cost that session, nor make a prompt left
/// unanswered before the restart new input: not in that request, and not in the
/// next one when none of them answered.
#[tokio::test]
async fn timed_out_launches_after_a_restart_keep_the_stored_session() {
    for launches in [2, ALL] {
        let fake = Fake::new();
        let (mut messages, stored) = idle(&fake, &fake.provider()).await;
        messages.extend([Message::user("left unanswered"), Message::user("session")]);
        let provider = fake.provider();
        let mut events = late_turn(&fake, &provider, &messages, Some(&stored), launches).await;
        if launches == ALL {
            assert_eq!(errors(&events), [(LATE.to_string(), None)], "{events:?}");
            assert_eq!(replay::sent(&fake), ["text"]);
            let stream = provider
                .complete(&messages, &tools(), SYSTEM, Some(&stored))
                .await
                .unwrap();
            events = stream.map(Result::unwrap).collect().await;
        }
        provider.shutdown().await;
        assert!(errors(&events).is_empty(), "{events:?}");
        let sent = replay::sent(&fake);
        assert_eq!(sent.len(), 2, "{sent:?}");
        let input = sent[1].rsplit("</previous_conversation>").next().unwrap();
        assert_eq!(
            (
                resumes(fake.launches().last().unwrap()),
                input.contains("left unanswered"),
            ),
            (true, false),
            "{launches}: (resumed, old prompt sent as new input); reply {:?}",
            text(&events)
        );
    }
}

/// The prompt was written, its child died, and only the relaunches timed out.
/// The error is word for word that of a prompt never written, so its text
/// cannot tell whether the prompt may be sent again. It is not.
#[tokio::test]
async fn a_written_prompt_ends_with_the_same_error() {
    let fake = Fake::new();
    let provider = fake.provider();
    let first = run_turn(&provider, &[Message::user("text")], None).await;
    let messages = [
        Message::user("text"),
        Message::assistant_text(&text(&first)),
        Message::user("crash"),
    ];
    let events = late_turn(&fake, &provider, &messages, None, 2).await;
    assert_eq!(errors(&events), [(LATE.to_string(), None)], "{events:?}");
    assert_eq!(restarts(&events), 0, "{events:?}");
    assert_eq!(replay::sent(&fake), ["text", "crash"], "written once");
    assert_eq!(left_running(&pids(&fake, "hung")).await, [""; 0]);
    provider.shutdown().await;
}

/// Cancelled while it launches, a request sends nothing, and no other launch
/// follows the one that was running.
#[tokio::test]
async fn a_request_cancelled_during_its_launch_sends_nothing() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (mut messages, _) = idle(&fake, &provider).await;
    messages.push(Message::user("session"));
    hang(&fake, 1, false);
    let stream = provider
        .complete(&messages, &tools(), SYSTEM, None)
        .await
        .unwrap();
    hung(&fake, 1).await;
    drop(stream);
    tokio::time::sleep(Duration::from_secs(1)).await;
    time_out(&fake, 1).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(fake.launches().len(), 2);
    assert_eq!(replay::sent(&fake), ["text"]);
    provider.shutdown().await;
}

/// Stopped while the CLI is started again for a follow-up that died, with or
/// without a word of it shown. It ran when the user stopped it, so nothing goes
/// on with it: not its wake, and not the next prompt.
#[tokio::test]
async fn a_follow_up_stopped_during_its_relaunch_is_over() {
    for command in ["selfexit", "selfexit quiet"] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = vec![Message::user(command)];
        let session = format!("session-fake-stopped-relaunch-{command}");
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
        hang(&fake, 1, false);
        let stream = provider
            .complete(&messages, &tools(), SYSTEM, None)
            .await
            .unwrap();
        hung(&fake, 1).await;
        drop(stream);
        time_out(&fake, 1).await;
        messages.push(Message::user("session"));
        let events = run_turn(&provider, &messages, None).await;
        assert!(
            provider.is_stale_wake(&wake),
            "{command}: it would run again"
        );
        assert!(text(&events).starts_with("session:"), "{events:?}");
        assert_eq!(replay::reported(&events), 0, "{events:?}");
        let sent = replay::sent(&fake);
        assert_eq!(sent.len(), 2, "{command}: {sent:?}");
        assert!(sent[1].ends_with("session"), "{sent:?}");
        provider.shutdown().await;
    }
}

/// The limits in real time, as the reported failure had them.
#[tokio::test]
#[ignore = "waits two real 60 s limits"]
async fn both_limits_take_two_minutes() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (mut messages, _) = idle(&fake, &provider).await;
    messages.push(Message::user("session"));
    hang(&fake, 2, false);
    let started = std::time::Instant::now();
    let stream = provider
        .complete(&messages, &tools(), SYSTEM, None)
        .await
        .unwrap();
    let events: Vec<StreamEvent> = stream.map(Result::unwrap).collect().await;
    let took = started.elapsed();
    assert!(errors(&events).is_empty(), "{events:?}");
    assert_eq!(replay::sent(&fake), ["text", "session"], "delivered once");
    assert!((120..135).contains(&took.as_secs()), "{took:?}");
    provider.shutdown().await;
}

/// A process the CLI started before it hung, one that ignores its closed pipes.
#[tokio::test]
async fn timed_out_launches_leave_no_helper_running() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (mut messages, _) = idle(&fake, &provider).await;
    messages.push(Message::user("session"));
    hang(&fake, 2, true);
    let stream = provider
        .complete(&messages, &tools(), SYSTEM, None)
        .await
        .unwrap();
    let both = async {
        time_out(&fake, 1).await;
        time_out(&fake, 2).await;
    };
    let (_, ()) = tokio::join!(stream.collect::<Vec<_>>(), both);
    assert_eq!(left_running(&pids(&fake, "hung")).await, [""; 0]);
    let helpers = pids(&fake, "helpers");
    assert_eq!(helpers.len(), 2);
    let left = left_running(&helpers).await;
    for pid in &left {
        jcode_env::command("kill")
            .args(["-9", pid])
            .status()
            .unwrap();
    }
    assert_eq!(left, [""; 0], "helpers still running");
}

/// A session whose CLI answered one prompt and then reads nothing more, and its
/// history with `prompt` after it.
async fn stalled(prompt: &str) -> (Fake, ClaudeCodeProvider, Vec<Message>) {
    let fake = Fake::new();
    let provider = fake.provider();
    std::fs::write(fake.root.join("stall"), "").unwrap();
    let first = run_turn(&provider, &[Message::user("text")], None).await;
    hung(&fake, 1).await;
    let answered = Message::assistant_text(&text(&first));
    let messages = vec![Message::user("text"), answered, Message::user(prompt)];
    (fake, provider, messages)
}

/// Run `messages`, passing the limit of a write that blocks.
async fn past_the_limit(
    fake: &Fake,
    provider: &ClaudeCodeProvider,
    messages: &[Message],
) -> Vec<StreamEvent> {
    let tools = tools();
    let turn = provider.complete(messages, &tools, SYSTEM, None);
    let events = turn.await.unwrap().map(Result::unwrap).collect();
    let clock = async {
        for _ in 0..15 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let hung = pids(fake, "hung");
            if hung.iter().any(|pid| !process_state(pid).is_empty()) {
                tokio::time::pause();
                tokio::time::advance(Duration::from_secs(61)).await;
                tokio::time::resume();
            }
        }
    };
    tokio::select! {
        events = events => events,
        () = clock => panic!("the turn hangs on its prompt"),
    }
}

/// A prompt larger than the pipe stays half written. At the limit, or when the
/// user stops it, the CLI goes with the half line. The prompt is not input
/// again: the next one names it.
#[tokio::test]
async fn a_prompt_the_cli_stops_reading_ends_and_is_not_sent_again() {
    for stopped in [false, true] {
        let (fake, provider, mut messages) = stalled(&"long prompt ".repeat(100_000)).await;
        if stopped {
            let tools = tools();
            let turn = provider.complete(&messages, &tools, SYSTEM, None);
            let turn = turn.await.unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
            drop(turn);
        } else {
            let events = past_the_limit(&fake, &provider, &messages).await;
            let errors = errors(&events);
            assert_eq!(errors.len(), 1, "{events:?}");
            assert!(errors[0].0.contains("stopped reading"), "{errors:?}");
        }
        assert_eq!(left_running(&pids(&fake, "hung")).await, [""; 0]);
        messages.push(Message::user("session"));
        let events = run_turn(&provider, &messages, None).await;
        assert!(text(&events).starts_with("session:resume:"), "{events:?}");
        let sent = replay::sent(&fake);
        assert_eq!(sent.len(), 2, "stopped={stopped}");
        assert!(sent[1].ends_with("</previous_conversation>\n\nsession"));
        assert!(sent[1].contains("long prompt long prompt"));
        provider.shutdown().await;
    }
}

/// Short enough to be named in full, so the resumed session goes on with it.
#[tokio::test]
async fn a_prompt_cut_at_the_limit_goes_on_as_context() {
    let (fake, provider, messages) = stalled(&"\u{1F642}".repeat(20_000)).await;
    replay::play(&fake, "This", "acked");
    let events = past_the_limit(&fake, &provider, &messages).await;
    assert_eq!(text(&events), "answer", "{events:?}");
    assert!(errors(&events).is_empty(), "{events:?}");
    let sent = replay::sent(&fake);
    assert_eq!(sent.len(), 2);
    let input = sent[1].rsplit("</previous_conversation>").next().unwrap();
    assert!(input.contains("the last request above"), "{input}");
    assert!(!input.contains('\u{1F642}'));
    assert_eq!(left_running(&pids(&fake, "hung")).await, [""; 0]);
    provider.shutdown().await;
}
