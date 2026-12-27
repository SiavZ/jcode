// Purpose: Exercise capture, adoption, abandonment and classification of held turns.
// Invariants: Keep pending and stale wake tokens distinguishable across repeated prompts.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/self_turn_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/self_turn.rs
// ├── external: serde_json [test]
// └── external: std [test]
// Purpose: Unit checks for held self-started turns and wake tokens.

use super::*;
use serde_json::json;

fn started() -> Value {
    json!({"type": "command_lifecycle", "state": "started", "command_uuid": "n1"})
}

#[test]
fn idle_noise_is_not_held() {
    let mut turns = SelfTurns::default();
    let end = json!({"type": "command_lifecycle", "state": "completed", "idle": true});
    assert!(turns.route_detached(end, || panic!("no wake")).0.is_some());
    let ping = json!({"type": "rate_limit_event"});
    assert!(turns.route_detached(ping, || panic!("no wake")).0.is_some());
    assert!(!turns.take_for_attach().1);
}

#[test]
fn self_started_turn_is_held_woken_once_and_adopted() {
    let mut turns = SelfTurns::default();
    let mut wakes = 0;
    let (idle, armed) = turns.route_detached(started(), || {
        wakes += 1;
        true
    });
    assert!(idle.is_none() && armed == Some(1));
    let ask = json!({"type": "control_request", "request": {"subtype": "can_use_tool"}});
    assert!(
        turns
            .route_detached(ask, || panic!("woken twice"))
            .0
            .is_none()
    );
    let (_, armed) = turns.route_detached(json!({"type": "result"}), || panic!());
    assert!(armed.is_none());
    assert_eq!(wakes, 1);

    let (lines, present) = turns.take_for_attach();
    assert!(present);
    assert_eq!(lines.len(), 3);
    assert!(turns.abandon(1).is_empty(), "adopted turns are not refused");
}

#[test]
fn unadopted_tool_requests_are_refused_after_the_wait() {
    let mut turns = SelfTurns::default();
    turns.route_detached(started(), || true);
    let ask = json!({"type": "control_request", "request_id": "r1"});
    turns.route_detached(ask.clone(), || true);
    let delta = json!({"type": "stream_event"});
    turns.route_detached(delta.clone(), || true);
    assert!(turns.abandon(0).is_empty(), "stale timer");
    assert_eq!(turns.abandon(1), vec![ask.clone()]);
    // Unadopted, token deltas are no longer kept, nor passed on once
    // adopted, until the turn's result.
    turns.route_detached(delta.clone(), || true);
    assert!(!turns.drops(&json!({"type": "assistant"})));
    assert!(turns.drops(&delta));
    // Later requests of the same turn are refused at once.
    assert_eq!(turns.route_detached(ask.clone(), || true).0, Some(ask));
    // The rest is still shown by the next turn.
    assert_eq!(turns.take_for_attach().0, vec![started()]);
}

#[test]
fn abandoned_turns_wake_again_and_keep_bounded_output() {
    let mut turns = SelfTurns::default();
    turns.route_detached(started(), || true);
    turns.route_detached(json!({"type": "result"}), || true);
    // A later turn joins the wake on its way and keeps its deadline.
    let (_, armed) = turns.route_detached(started(), || panic!("no second wake"));
    assert_eq!(armed, None);
    for _ in 0..ABANDONED_KEEP + 50 {
        turns.route_detached(json!({"type": "assistant"}), || true);
    }
    turns.abandon(1);
    assert_eq!(turns.lines.len(), ABANDONED_KEEP);
    turns.route_detached(json!({"type": "assistant"}), || panic!("no wake"));
    assert_eq!(turns.lines.len(), ABANDONED_KEEP, "trimmed as it arrives");
    turns.route_detached(json!({"type": "result"}), || true);
    // The next self-started turn asks for a new wake.
    let mut wakes = 0;
    let (_, armed) = turns.route_detached(started(), || {
        wakes += 1;
        true
    });
    assert_eq!((wakes, armed), (1, Some(2)));
}

#[test]
fn limit_event_right_before_a_self_started_turn_is_part_of_it() {
    let mut turns = SelfTurns::default();
    let limit = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected"}});
    assert!(turns.route_detached(limit.clone(), || panic!()).0.is_some());
    turns.route_detached(json!({"type": "assistant"}), || true);
    assert_eq!(turns.take_for_attach().0[0], limit);
    // One followed by anything else is not.
    let mut turns = SelfTurns::default();
    turns.route_detached(limit, || panic!());
    turns.route_detached(json!({"type": "system"}), || panic!());
    turns.route_detached(json!({"type": "assistant"}), || true);
    assert_eq!(
        turns.take_for_attach().0,
        vec![json!({"type": "assistant"})]
    );
}

#[test]
fn limit_event_after_held_turns_goes_last() {
    let mut turns = SelfTurns::default();
    turns.route_detached(started(), || true);
    turns.route_detached(json!({"type": "result"}), || true);
    let limit = json!({"type": "rate_limit_event"});
    turns.route_detached(limit.clone(), || panic!());
    let (lines, present) = turns.take_for_attach();
    assert!(present);
    assert_eq!(lines.last(), Some(&limit));
    // Routed back unread, it waits for the next turn again.
    turns.route_detached(limit.clone(), || panic!());
    turns.route_detached(json!({"type": "assistant"}), || true);
    assert_eq!(turns.take_for_attach().0[0], limit);
}

#[test]
fn no_session_means_answer_idle() {
    let mut turns = SelfTurns::default();
    assert!(turns.route_detached(started(), || false).0.is_some());
}

#[test]
fn attached_lines_are_tagged_until_the_self_started_result() {
    let mut turns = SelfTurns::default();
    turns.route_detached(started(), || true);
    turns.take_for_attach();
    assert!(turns.deliver_attached(&json!({"type": "assistant"})));
    assert!(turns.deliver_attached(&json!({"type": "result"})));
    assert!(!turns.deliver_attached(&json!({"type": "assistant"})));
}

#[test]
fn leftover_turn_after_detach_is_woken_again() {
    let mut turns = SelfTurns::default();
    turns.route_detached(started(), || true);
    turns.take_for_attach();
    // The adopting turn ended at an earlier result; this one is still running.
    assert_eq!(turns.after_detach(|| true), Ok(Some(2)));
    assert_eq!(turns.after_detach(|| panic!("already pending")), Ok(None));
}

#[test]
fn only_an_unread_turn_of_a_dead_process_is_woken_again() {
    let mut turns = SelfTurns::default();
    turns.route_detached(started(), || true);
    turns.take_for_attach();
    turns.died();
    assert_eq!(turns.after_detach(|| panic!("already read")), Ok(None));

    turns.route_detached(started(), || true);
    turns.take_for_attach();
    turns.route_detached(json!({"type": "assistant"}), || true);
    turns.died();
    assert!(matches!(turns.after_detach(|| true), Ok(Some(_))));
}

#[test]
fn wake_input_detection() {
    let issued = || {
        let mut tokens = WakeTokens::default();
        tokens.issue("t1".into(), false);
        tokens.issue("t2".into(), false);
        tokens
    };
    let split = |texts: &[String], tokens: &mut WakeTokens| {
        let mut texts = texts.to_vec();
        let wakes = split_wakes(&mut texts, tokens);
        (wakes, texts)
    };
    let wake = format!("[2026-12-02T07:08:46Z] {}", wake_message("t1"));
    let mut tokens = issued();
    let (wakes, rest) = split(std::slice::from_ref(&wake), &mut tokens);
    assert_eq!(
        (wakes.live, wakes.only, rest),
        (vec!["t1".into()], true, vec![])
    );
    assert_eq!(tokens.live, vec!["t2"], "a used wake is spent");
    assert!(tokens.is_stale(&wake) && !tokens.is_stale(&wake_message("t2")));
    // A spent wake still adopts (nothing), and is never sent as a prompt.
    let (wakes, rest) = split(std::slice::from_ref(&wake), &mut tokens);
    assert!(wakes.only && wakes.live.is_empty() && rest.is_empty());
    let mut tokens = issued();
    let reminder = "<system-reminder>\nfirst\n\nsecond\n</system-reminder>";
    let (wakes, rest) = split(&[wake.clone(), reminder.into()], &mut tokens);
    assert!(wakes.only && rest == [reminder]);
    let joined = format!("{}\n\n{}", wake_message("t1"), wake_message("t2"));
    let mut tokens = issued();
    assert!(split(&[joined], &mut tokens).0.only && tokens.live.is_empty());
    // A wake beside a real prompt is stripped and its token spent.
    let mut tokens = issued();
    let (wakes, rest) = split(&[wake.clone(), "fix the test".into()], &mut tokens);
    assert_eq!(
        (wakes.only, wakes.live, rest),
        (false, vec!["t1".into()], vec!["fix the test".into()])
    );
    let (wakes, rest) = split(&[format!("{}\n\nplease", wake_message("t2"))], &mut tokens);
    assert_eq!(
        (wakes.only, wakes.live, rest),
        (false, vec!["t2".into()], vec!["please".into()])
    );
    // The child holding a wake's output was replaced, or was being
    // replaced when it sent the wake.
    let mut tokens = issued();
    tokens.lose_all();
    tokens.issue("t3".into(), true);
    tokens.spend_all();
    assert!(!tokens.is_stale(&wake) && !tokens.is_stale(&wake_message("t3")));
    assert_eq!(
        split(std::slice::from_ref(&wake), &mut tokens).0.lost,
        vec!["t1"]
    );
    for text in [
        "hello".to_string(),
        // The bare notice, or a user's text or tags around it.
        WAKE_MESSAGE.to_string(),
        format!("What does \"{}\" mean?", wake_message("t1")),
        format!("[a] explain [b] {}", wake_message("t1")),
    ] {
        let mut tokens = issued();
        let (wakes, rest) = split(std::slice::from_ref(&text), &mut tokens);
        assert_eq!(
            (wakes, rest),
            (Wakes::default(), vec![text.clone()]),
            "{text}"
        );
        assert_eq!(tokens.live, issued().live, "nothing spent: {text}");
        assert!(!tokens.is_stale(&text), "{text}");
    }
}

/// Only text, thinking and known bookkeeping leave a turn's doing in no doubt.
/// Every other line, also one of a kind not known here, may stand for an act.
#[test]
fn a_turn_only_talked_until_a_line_that_may_have_acted() {
    let event = |event: Value| json!({"type": "stream_event", "event": event});
    let blocks =
        |kind: &str| json!({"type": "assistant", "message": {"content": [{"type": kind}]}});
    let talk = [
        started(),
        blocks("text"),
        blocks("thinking"),
        event(json!({"type": "content_block_start", "content_block": {"type": "text"}})),
        event(json!({"type": "content_block_delta", "delta": {"type": "text_delta"}})),
        json!({"type": "system", "subtype": "init"}),
        json!({"type": "system", "subtype": "task_notification"}),
    ];
    let acts = [
        blocks("tool_use"),
        blocks("server_tool_use"),
        event(json!({"type": "content_block_start", "content_block": {"type": "tool_use"}})),
        event(json!({"type": "content_block_delta", "delta": {"type": "input_json_delta"}})),
        json!({"type": "user", "message": {"content": [{"type": "tool_result"}]}}),
        json!({"type": "assistant", "parent_tool_use_id": "toolu_1", "message": {"content": []}}),
        json!({"type": "control_request", "request": {"subtype": "can_use_tool"}}),
        json!({"type": "system", "subtype": "task_started"}),
        json!({"type": "tool_progress"}),
        json!({"type": "not_known_yet"}),
    ];
    for act in &acts {
        // Held before a turn adopts it, or read while one does.
        for held in [true, false] {
            let mut turns = SelfTurns::default();
            for line in &talk {
                turns.route_detached(line.clone(), || true);
            }
            assert!(!turns.acted);
            if held {
                turns.route_detached(act.clone(), || true);
            } else {
                turns.take_for_attach();
                assert!(turns.deliver_attached(act));
            }
            assert!(turns.acted, "{act}");
        }
    }
    // Lines of an abandoned turn are dropped, so it counts as acting.
    let mut turns = SelfTurns::default();
    turns.route_detached(started(), || true);
    turns.abandon(1);
    assert!(turns.acted);
}

#[test]
fn background_subagent_lines_do_not_start_a_turn() {
    let mut turns = SelfTurns::default();
    let sub = json!({"type": "assistant", "parent_tool_use_id": "toolu_agent"});
    assert!(turns.route_detached(sub, || panic!("no wake")).0.is_some());
    let ask = json!({"type": "control_request", "request": {"subtype": "can_use_tool"}});
    assert!(turns.route_detached(ask, || panic!("no wake")).0.is_some());
    let own = json!({"type": "assistant", "parent_tool_use_id": null});
    assert_eq!(turns.route_detached(own, || true).1, Some(1));
}
