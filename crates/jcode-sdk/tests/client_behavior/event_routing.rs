// Purpose: Check that every subscription gets its events and only those of its own session.
// Invariants: A subscriber never takes an event away from another subscriber.
// Outbound module/file tree:
// crates/jcode-sdk/tests/client_behavior/event_routing.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/tests/client_behavior.rs
// └── external: std [test]
use super::*;

/// Two subscriptions both see every event: one loop rendering the session must
/// not starve another waiting for a single acknowledgement.
#[test]
fn every_subscriber_sees_every_event() {
    let (ready_tx, ready_rx) = channel();
    let client = fake_harness(move |frame, writer| {
        if let ApiRequest::Ping = frame.request {
            reply(frame, ApiEvent::Pong, writer);
            for i in 0..3 {
                push(
                    ApiEvent::TextDelta {
                        message_id: None,
                        session_id: "s1".to_string(),
                        text: format!("chunk{i}"),
                    },
                    writer,
                );
            }
            push(
                ApiEvent::TurnDone {
                    session_id: "s1".to_string(),
                    success: None,
                    stop_reason: None,
                    pending_soft_interrupts: None,
                },
                writer,
            );
            let _ = ready_tx.send(());
        }
    });

    let first = client.events(Some("s1"));
    let second = client.events(None);
    client.ping().expect("ping");
    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the fake harness must have pushed its events");

    for stream in [&first, &second] {
        let mut text = String::new();
        loop {
            match stream.next_timeout(Duration::from_secs(5)) {
                Some(ApiEvent::TextDelta { text: chunk, .. }) => text.push_str(&chunk),
                Some(ApiEvent::TurnDone { .. }) | None => break,
                Some(_) => continue,
            }
        }
        assert_eq!(text, "chunk0chunk1chunk2");
    }
}

/// A session filter keeps another session's stream out. A dashboard attached
/// to one session must not render another's deltas into it.
#[test]
fn a_filtered_subscription_only_sees_its_own_session() {
    let client = fake_harness(|frame, writer| {
        if let ApiRequest::Ping = frame.request {
            reply(frame, ApiEvent::Pong, writer);
            push(
                ApiEvent::TextDelta {
                    message_id: None,
                    session_id: "other".to_string(),
                    text: "not mine".to_string(),
                },
                writer,
            );
            push(
                ApiEvent::TextDelta {
                    message_id: None,
                    session_id: "mine".to_string(),
                    text: "mine".to_string(),
                },
                writer,
            );
        }
    });
    let stream = client.events(Some("mine"));
    client.ping().expect("ping");
    match stream.next_timeout(Duration::from_secs(5)) {
        Some(ApiEvent::TextDelta {
            text, session_id, ..
        }) => {
            assert_eq!(session_id, "mine");
            assert_eq!(text, "mine", "the other session's delta leaked through");
        }
        other => panic!("expected a text delta for `mine`, got {other:?}"),
    }
}

#[test]
fn recovery_events_are_delivered_and_filtered_by_session() {
    let client = fake_harness(|frame, writer| {
        if let ApiRequest::Ping = frame.request {
            reply(frame, ApiEvent::Pong, writer);
            for session_id in ["other", "mine"] {
                push(
                    ApiEvent::SessionRecovery {
                        session_id: session_id.into(),
                        continuation_message: "continue task".into(),
                        reconnect_notice: Some("reconnected".into()),
                    },
                    writer,
                );
            }
        }
    });
    let stream = client.events(Some("mine"));
    let all = client.events(None);
    client.ping().expect("ping");
    assert_eq!(
        stream.next_timeout(Duration::from_secs(5)),
        Some(ApiEvent::SessionRecovery {
            session_id: "mine".into(),
            continuation_message: "continue task".into(),
            reconnect_notice: Some("reconnected".into()),
        })
    );
    for expected in ["other", "mine"] {
        assert!(
            matches!(all.next_timeout(Duration::from_secs(5)), Some(ApiEvent::SessionRecovery {session_id, ..}) if session_id == expected)
        );
    }
}

#[test]
fn side_panel_events_hydrate_before_attach_and_route_only_to_matching_session() {
    let client = fake_harness(|frame, writer| {
        if let ApiRequest::AttachSession { session_id } = &frame.request {
            for sid in ["other", session_id.as_str()] {
                push(
                    ApiEvent::SidePanelState {
                        session_id: sid.into(),
                        snapshot: jcode_sdk::SidePanelSnapshot {
                            focus_revision: 0,
                            focused_page_id: Some("notes".into()),
                            pages: vec![jcode_sdk::SidePanelPage {
                                id: "notes".into(),
                                content: "# Notes".into(),
                                ..Default::default()
                            }],
                        },
                    },
                    writer,
                );
            }
            reply(
                frame,
                ApiEvent::Attached {
                    session: session(session_id),
                },
                writer,
            );
        }
    });
    let ours = client.events(Some("s1"));
    let other = client.events(Some("other"));
    let all = client.events(None);
    client.attach_session("s1").unwrap();
    for (stream, expected) in [(&ours, "s1"), (&other, "other")] {
        let event = stream.next_timeout(Duration::from_secs(1)).unwrap();
        assert!(
            matches!(event, ApiEvent::SidePanelState { session_id, snapshot } if session_id == expected && snapshot.pages[0].content == "# Notes")
        );
        assert!(stream.next_timeout(Duration::from_millis(20)).is_none());
    }
    for expected in ["other", "s1"] {
        assert!(
            matches!(all.next_timeout(Duration::from_secs(1)).unwrap(), ApiEvent::SidePanelState { session_id, .. } if session_id == expected)
        );
    }
}
