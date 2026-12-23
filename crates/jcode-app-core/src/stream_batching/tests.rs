// Purpose: Check foreground, unfocused and hidden client delivery under controlled time.
// Invariants: Preserve payloads on disconnection and never delay focused output.
// Outbound module/file tree:
// crates/jcode-app-core/src/stream_batching/tests.rs
// ├── crates/jcode-app-core/src/stream_batching.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

fn text(event: ServerEvent) -> String {
    match event {
        ServerEvent::TextDelta { text } => format!("text:{text}"),
        ServerEvent::ReasoningDelta { text } => format!("reasoning:{text}"),
        ServerEvent::TextDone => "done".to_string(),
        ServerEvent::ToolInput { id, delta } => {
            format!("input[{}]:{delta}", id.unwrap_or_default())
        }
        other => panic!("unexpected event {other:?}"),
    }
}

fn delta(text: &str) -> ServerEvent {
    ServerEvent::TextDelta { text: text.into() }
}

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn disconnected_sender_returns_original_payload_for_all_send_paths() {
    for batched in [false, true] {
        let session = format!("batch-closed-{batched}");
        let connection = format!("{session}-client");
        if batched {
            set_connection_focus(&connection, &session, false, false);
            note_session_targets(&session, &ids(&[&connection]));
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let sender = BatchingSender::new(tx, session);
        drop(rx);
        let payload = "original delta".repeat(128);
        let original = payload.as_ptr();
        let error = sender
            .send(ServerEvent::TextDelta { text: payload })
            .unwrap_err();
        let ServerEvent::TextDelta { text } = error.0 else {
            panic!("expected original text delta");
        };
        assert_eq!(text.as_ptr(), original);
        assert!(matches!(
            sender.send(ServerEvent::TextDone).unwrap_err().0,
            ServerEvent::TextDone
        ));
        assert!(sender.deadline().is_none());
        if batched {
            forget_connection(&connection);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn unreported_or_focused_clients_keep_every_delta() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sender = BatchingSender::new(tx, "batch-s1".into());
    // An older client never reports focus, so it counts as focused.
    note_session_targets("batch-s1", &ids(&["batch-s1-old"]));
    sender.send(delta("a")).unwrap();
    sender.send(delta("b")).unwrap();
    assert_eq!(text(rx.try_recv().unwrap()), "text:a");
    assert_eq!(text(rx.try_recv().unwrap()), "text:b");

    // One unfocused and one silent client: still not batched.
    set_connection_focus("batch-s1-new", "batch-s1", false, false);
    note_session_targets("batch-s1", &ids(&["batch-s1-old", "batch-s1-new"]));
    sender.send(delta("c")).unwrap();
    assert_eq!(text(rx.try_recv().unwrap()), "text:c");
    assert!(sender.deadline().is_none());
    forget_connection("batch-s1-new");
}

#[tokio::test(start_paused = true)]
async fn unfocused_session_coalesces_text_until_the_deadline() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sender = BatchingSender::new(tx, "batch-s2".into());
    set_connection_focus("batch-s2-a", "batch-s2", false, false);
    set_connection_focus("batch-s2-b", "batch-s2", false, false);
    note_session_targets("batch-s2", &ids(&["batch-s2-a", "batch-s2-b"]));
    assert!(session_batches("batch-s2"));

    sender.send(delta("one ")).unwrap();
    let deadline = sender.deadline().expect("held text has a deadline");
    sender.send(delta("two ")).unwrap();
    assert_eq!(sender.deadline(), Some(deadline), "deadline is per batch");
    assert!(rx.try_recv().is_err());

    // The stream loop's timer path.
    tokio::time::sleep_until(deadline).await;
    sender.flush();
    assert_eq!(text(rx.try_recv().unwrap()), "text:one two ");
    assert!(sender.deadline().is_none());

    // A delta arriving past the deadline flushes without the timer.
    sender.send(delta("three ")).unwrap();
    tokio::time::advance(UNFOCUSED_TEXT_BATCH).await;
    sender.send(delta("four")).unwrap();
    assert_eq!(text(rx.try_recv().unwrap()), "text:three four");
    forget_connection("batch-s2-a");
    forget_connection("batch-s2-b");
}

#[tokio::test(start_paused = true)]
async fn other_events_and_kind_changes_flush_held_text_in_order() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sender = BatchingSender::new(tx, "batch-s3".into());
    set_connection_focus("batch-s3-a", "batch-s3", false, false);
    note_session_targets("batch-s3", &ids(&["batch-s3-a"]));

    sender
        .send(ServerEvent::ReasoningDelta { text: "hm".into() })
        .unwrap();
    sender.send(delta("an")).unwrap();
    sender.send(delta("swer")).unwrap();
    sender.send(ServerEvent::TextDone).unwrap();
    assert_eq!(text(rx.try_recv().unwrap()), "reasoning:hm");
    assert_eq!(text(rx.try_recv().unwrap()), "text:answer");
    assert_eq!(text(rx.try_recv().unwrap()), "done");

    // Dropping the sender (an early return from the turn) loses nothing.
    sender.send(delta("tail")).unwrap();
    drop(sender);
    assert_eq!(text(rx.try_recv().unwrap()), "text:tail");
    forget_connection("batch-s3-a");
}

#[tokio::test(start_paused = true)]
async fn tool_input_coalesces_per_tool_and_never_merges_across_tools() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sender = BatchingSender::new(tx, "batch-s5".into());
    set_connection_focus("batch-s5-a", "batch-s5", false, false);
    note_session_targets("batch-s5", &ids(&["batch-s5-a"]));
    let input = |id: &str, delta: &str| ServerEvent::ToolInput {
        id: Some(id.into()),
        delta: delta.into(),
    };

    sender.send(input("t1", "{\"path\":")).unwrap();
    sender.send(input("t1", "\"a.rs\"}")).unwrap();
    assert!(rx.try_recv().is_err());
    // Interleaved parallel tool calls keep their own argument streams.
    sender.send(input("t2", "{}")).unwrap();
    assert_eq!(
        text(rx.try_recv().unwrap()),
        "input[t1]:{\"path\":\"a.rs\"}"
    );
    assert!(rx.try_recv().is_err());
    sender.send(delta("next")).unwrap();
    assert_eq!(text(rx.try_recv().unwrap()), "input[t2]:{}");
    sender.flush();
    assert_eq!(text(rx.try_recv().unwrap()), "text:next");
    forget_connection("batch-s5-a");
}

#[tokio::test(start_paused = true)]
async fn gaining_focus_or_detaching_stops_batching() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sender = BatchingSender::new(tx, "batch-s4".into());
    set_connection_focus("batch-s4-a", "batch-s4", false, false);
    note_session_targets("batch-s4", &ids(&["batch-s4-a"]));
    sender.send(delta("held")).unwrap();
    assert!(rx.try_recv().is_err());

    set_connection_focus("batch-s4-a", "batch-s4", true, false);
    assert!(!session_batches("batch-s4"));
    sender.send(delta("live")).unwrap();
    assert_eq!(text(rx.try_recv().unwrap()), "text:held");
    assert_eq!(text(rx.try_recv().unwrap()), "text:live");

    // Unfocused again, then the client goes away: no attached client means
    // nothing is known about who will read the stream, so do not batch.
    set_connection_focus("batch-s4-a", "batch-s4", false, false);
    note_session_targets("batch-s4", &ids(&["batch-s4-a"]));
    assert!(session_batches("batch-s4"));
    note_session_targets("batch-s4", &ids(&[]));
    assert!(!session_batches("batch-s4"));

    // A connection whose report was forgotten is unknown again.
    note_session_targets("batch-s4", &ids(&["batch-s4-a"]));
    assert!(session_batches("batch-s4"));
    forget_connection("batch-s4-a");
    note_session_targets("batch-s4", &ids(&["batch-s4-a"]));
    assert!(!session_batches("batch-s4"));
}

#[tokio::test(start_paused = true)]
async fn hidden_sessions_batch_longer_until_any_window_is_in_view() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sender = BatchingSender::new(tx, "batch-s6".into());
    let both = ids(&["batch-s6-a", "batch-s6-b"]);
    set_connection_focus("batch-s6-a", "batch-s6", false, true);
    set_connection_focus("batch-s6-b", "batch-s6", false, true);
    note_session_targets("batch-s6", &both);
    assert_eq!(session_batch_period("batch-s6"), Some(HIDDEN_TEXT_BATCH));

    let start = Instant::now();
    sender.send(delta("a")).unwrap();
    assert_eq!(sender.deadline(), Some(start + HIDDEN_TEXT_BATCH));
    tokio::time::advance(UNFOCUSED_TEXT_BATCH * 2).await;
    sender.send(delta("b")).unwrap();
    assert!(rx.try_recv().is_err(), "hidden text waits the long period");

    // One of the two windows comes into view, still unfocused: the batch
    // already held is cut to the short period.
    set_connection_focus("batch-s6-b", "batch-s6", false, false);
    assert_eq!(session_batch_period("batch-s6"), Some(UNFOCUSED_TEXT_BATCH));
    let now = Instant::now();
    sender.send(delta("c")).unwrap();
    assert_eq!(sender.deadline(), Some(now + UNFOCUSED_TEXT_BATCH));
    // The fanout reaches the same answer from the two reports.
    note_session_targets("batch-s6", &both);
    assert_eq!(session_batch_period("batch-s6"), Some(UNFOCUSED_TEXT_BATCH));
    note_session_targets("batch-s6", &ids(&["batch-s6-b", "batch-s6-a"]));
    assert_eq!(session_batch_period("batch-s6"), Some(UNFOCUSED_TEXT_BATCH));

    // A client that never reported is never batched, hidden peers or not.
    note_session_targets("batch-s6", &ids(&["batch-s6-a", "batch-s6-old"]));
    assert_eq!(session_batch_period("batch-s6"), None);
    sender.flush();
    assert_eq!(text(rx.try_recv().unwrap()), "text:abc");
    forget_connection("batch-s6-a");
    forget_connection("batch-s6-b");
}
