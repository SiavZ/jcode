// Purpose: Run client correlation, filtering and late-reply regressions against a socket-pair harness.
// Invariants: Every connection negotiates Hello before the supplied callback receives requests. Notifications remain distinct from replies.
// Outbound module/file tree:
// crates/jcode-sdk/tests/client_behavior.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/lib.rs
// ├── crates/jcode-sdk/tests/client_behavior/additional_tests.rs
// ├── crates/jcode-sdk/tests/client_behavior/protocol_disconnect.rs
// ├── crates/jcode-sdk/tests/client_behavior/protocol_partial_disconnect.rs
// ├── crates/jcode-sdk/tests/client_behavior/rewind_tests.rs
// ├── crates/jcode-sdk/tests/client_behavior/runtime_and_files.rs
// ├── crates/jcode-sdk/tests/client_behavior/session_options.rs
// ├── crates/jcode-sdk/tests/client_behavior/soft_interrupt_tests.rs
// ├── crates/jcode-sdk/tests/client_behavior/terminal_outcome.rs
// ├── crates/jcode-sdk/tests/client_behavior/tools.rs
// ├── crates/jcode-sdk/tests/client_behavior/turns.rs
// ├── crates/jcode-sdk/tests/client_behavior/usage.rs
// ├── crates/jcode-sdk/tests/turn-parity.json
// ├── external: serde_json [test]
// └── external: std [test]
//! Client correlation and streaming against a fake harness on real socket pairs.

#![cfg(unix)]

use jcode_harness_api::{
    API_VERSION_MAJOR, ApiEvent, ApiRequest, ClientFrame, ModelRouteInfo, ServerFrame, SessionInfo,
    TextMatch, read_frame, write_frame,
};
use jcode_sdk::{ConnectOptions, JcodeClient, SearchTextOptions, Transport};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::channel;
use std::time::Duration;

#[path = "client_behavior/protocol_disconnect.rs"]
mod protocol_disconnect;
#[path = "client_behavior/protocol_partial_disconnect.rs"]
mod protocol_partial_disconnect;
#[path = "client_behavior/usage.rs"]
mod usage;

/// A socket-pair transport, so the test drives the client over the same code
/// path a real connection uses.
struct PairTransport(UnixStream);

#[path = "client_behavior/rewind_tests.rs"]
mod rewind_tests;

impl Transport for PairTransport {
    fn split(
        self: Box<Self>,
    ) -> jcode_sdk::Result<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)> {
        let writer = self.0.try_clone().expect("socket pair must clone");
        Ok((Box::new(BufReader::new(self.0)), Box::new(writer)))
    }
}

fn session(id: &str) -> SessionInfo {
    SessionInfo {
        edit_stats: None,
        user_connected: false,
        parent_session_id: None,
        agent_label: None,
        swarm_status: None,
        session_id: id.to_string(),
        working_dir: None,
        title: None,
        status: "idle".to_string(),
        transcript_bytes: None,
        saved: false,
        updated_at_ms: None,
        last_active_at_ms: None,
        archived: false,
        archived_at_ms: None,
        save_label: None,
    }
}

/// Start a fake harness on one end of a socket pair. `handle` is called for
/// every client frame with a writer for replies.
fn fake_harness(handle: impl Fn(&ClientFrame, &mut dyn Write) + Send + 'static) -> JcodeClient {
    fake_harness_with_timeout(Duration::from_secs(5), handle)
}

fn fake_harness_with_timeout(
    timeout: Duration,
    handle: impl Fn(&ClientFrame, &mut dyn Write) + Send + 'static,
) -> JcodeClient {
    let (ours, theirs) = UnixStream::pair().expect("socket pair");
    std::thread::spawn(move || {
        let mut reader = BufReader::new(theirs.try_clone().expect("clone"));
        let mut writer = theirs;
        while let Ok(frame) = read_frame::<_, ClientFrame>(&mut reader) {
            // The handshake is boilerplate every test would repeat.
            if let ApiRequest::Hello { .. } = frame.request {
                let reply = ServerFrame {
                    v: API_VERSION_MAJOR,
                    reply_to: Some(frame.id),
                    event: ApiEvent::HelloOk {
                        version: API_VERSION_MAJOR,
                        server: "fake-harness/1.0".to_string(),
                        capabilities: vec!["sessions".to_string()],
                    },
                };
                write_frame(&mut writer, &reply).expect("hello reply");
                continue;
            }
            handle(&frame, &mut writer);
        }
    });
    JcodeClient::connect_with(
        Box::new(PairTransport(ours)),
        ConnectOptions {
            request_timeout: Some(timeout),
            ensure_runtime: false,
            ..Default::default()
        },
    )
    .expect("handshake must succeed")
}

fn reply(frame: &ClientFrame, event: ApiEvent, writer: &mut dyn Write) {
    let out = ServerFrame {
        v: API_VERSION_MAJOR,
        reply_to: Some(frame.id),
        event,
    };
    write_frame(&mut { writer }, &out).expect("reply");
}

fn push(event: ApiEvent, writer: &mut dyn Write) {
    let out = ServerFrame {
        v: API_VERSION_MAJOR,
        reply_to: None,
        event,
    };
    write_frame(&mut { writer }, &out).expect("push");
}

#[path = "client_behavior/soft_interrupt_tests.rs"]
mod soft_interrupt_tests;

#[test]
fn history_snapshot_has_an_exact_reader_boundary_for_repeated_prompts() {
    let prompt = || ApiEvent::PeerUserMessage {
        session_id: "s".into(),
        content: "again".into(),
    };
    let client = fake_harness(move |frame, writer| {
        assert!(matches!(frame.request, ApiRequest::GetHistory { .. }));
        push(
            ApiEvent::PeerUserMessage {
                session_id: "other".into(),
                content: "unrelated".into(),
            },
            writer,
        );
        push(prompt(), writer);
        reply(
            frame,
            ApiEvent::History {
                session_id: "s".into(),
                messages: vec![jcode_sdk::HistoryMessage {
                    role: "user".into(),
                    content: "again".into(),
                    tool: None,
                    response_stats: None,
                }],
                images: vec![],
            },
            writer,
        );
        push(prompt(), writer);
    });
    let stream = client.events(Some("s"));
    let observer = client.events(Some("s"));
    for _ in 0..8 {
        let snapshot = stream.history_snapshot(&client, "s").unwrap();
        assert_eq!(snapshot.messages[0].content, "again");
        assert_eq!(snapshot.preceding, vec![prompt()]);
        assert_eq!(stream.next_timeout(Duration::from_secs(2)), Some(prompt()));
        assert_eq!(
            observer.next_timeout(Duration::from_secs(2)),
            Some(prompt())
        );
        assert_eq!(
            observer.next_timeout(Duration::from_secs(2)),
            Some(prompt())
        );
    }
}

#[test]
fn failed_snapshot_does_not_consume_live_events_or_cross_connections() {
    let client = fake_harness(|frame, writer| {
        push(
            ApiEvent::PeerUserMessage {
                session_id: "s".into(),
                content: "keep".into(),
            },
            writer,
        );
        reply(
            frame,
            ApiEvent::Error {
                code: jcode_sdk::api::ErrorCode::Internal,
                message: "try again".into(),
            },
            writer,
        );
    });
    let other = fake_harness(|_, _| panic!("wrong connection"));
    let stream = client.events(None);
    assert!(
        matches!(stream.history_snapshot(&other, "s"), Err(e) if e.kind == jcode_sdk::ErrorKind::InvalidOption)
    );
    assert!(stream.history_snapshot(&client, "s").is_err());
    assert!(
        matches!(stream.next_timeout(Duration::ZERO), Some(ApiEvent::PeerUserMessage { content, .. }) if content == "keep")
    );
}

#[path = "client_behavior/runtime_and_files.rs"]
mod runtime_and_files;

#[path = "client_behavior/session_options.rs"]
mod session_options;
#[path = "client_behavior/tools.rs"]
mod tools;
#[path = "client_behavior/turns.rs"]
mod turns;

/// An error frame becomes a typed failure with the wire code, so a caller can
/// branch on the cause rather than matching on prose.
#[test]
fn an_error_frame_becomes_a_typed_failure() {
    let client = fake_harness(|frame, writer| {
        reply(
            frame,
            ApiEvent::Error {
                code: jcode_harness_api::ErrorCode::UnknownSession,
                message: "no such session".to_string(),
            },
            writer,
        );
    });
    let error = client.attach_session("gone").expect_err("must fail");
    assert_eq!(error.code(), "unknown_session");
    assert!(error.message.contains("no such session"));
}

/// A reply of the wrong kind is a distinct failure from a harness error: it
/// means the client and server disagree about the protocol, not that the
/// request was refused.
#[test]
fn a_reply_of_the_wrong_kind_is_reported_as_such() {
    let client = fake_harness(|frame, writer| reply(frame, ApiEvent::Pong, writer));
    let error = client.list_sessions().expect_err("must fail");
    assert_eq!(error.code(), "unexpected_reply");
}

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
fn send_system_reminder_is_hidden_and_does_not_wait_for_acceptance() {
    let (sent, received) = channel();
    let client = fake_harness(move |frame, _writer| {
        sent.send(frame.request.clone()).unwrap();
        // Deliberately no reply or message_accepted event.
    });
    client
        .send_system_reminder("mine", "continue task")
        .unwrap();
    assert_eq!(
        received.recv_timeout(Duration::from_secs(5)).unwrap(),
        ApiRequest::SendMessage {
            session_id: "mine".into(),
            content: String::new(),
            system_reminder: Some("continue task".into()),
            images: vec![],
            no_reply: false,
        }
    );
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

#[path = "client_behavior/terminal_outcome.rs"]
mod terminal_outcome;

#[path = "client_behavior/additional_tests.rs"]
mod additional_the_handshake_reports_the_server_and_its_capabilities;

#[test]
fn expired_request_errors_do_not_end_turns_but_notification_errors_do() {
    let expired = std::cell::Cell::new(0);
    let client = fake_harness_with_timeout(Duration::from_millis(200), move |frame, mut writer| {
        let error = ApiEvent::Error {
            code: jcode_harness_api::ErrorCode::UnknownSession,
            message: "rejected".into(),
        };
        match &frame.request {
            ApiRequest::ListSessions { .. } => expired.set(frame.id),
            ApiRequest::SendMessage { content, .. } if content == "reject" => {
                reply(frame, error, writer);
            }
            ApiRequest::SendMessage { .. } => {
                let late = ServerFrame::reply(expired.get(), error);
                write_frame(&mut writer, &late).unwrap();
                push(
                    ApiEvent::TurnDone {
                        session_id: "s1".into(),
                        success: Some(true),
                        stop_reason: None,
                        pending_soft_interrupts: None,
                    },
                    writer,
                );
            }
            _ => unreachable!(),
        }
    });
    assert_eq!(client.list_sessions().unwrap_err().code(), "timeout");
    client.run("s1", "hello", Default::default()).unwrap();
    let error = client.run("s1", "reject", Default::default()).unwrap_err();
    assert_eq!(error.code(), "unknown_session");
}

#[test]
fn switching_attachments_does_not_leak_applet_images_or_wake_requests() {
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("turn-parity.json")).unwrap();
    let events: Vec<ApiEvent> = serde_json::from_value(fixtures["other_session"].clone()).unwrap();
    let expected = events.clone();
    let client = fake_harness(move |frame, writer| {
        if let ApiRequest::AttachSession { session_id } = &frame.request {
            reply(
                frame,
                ApiEvent::Attached {
                    session: session(session_id),
                },
                writer,
            );
            if session_id == "s2" {
                for event in &events {
                    push(event.clone(), writer);
                }
                push(
                    ApiEvent::MessageAccepted {
                        session_id: "s1".into(),
                    },
                    writer,
                );
            }
        }
    });
    client.attach_session("s1").unwrap();
    let first = client.events(Some("s1"));
    let second = client.events(Some("s2"));
    client.attach_session("s2").unwrap();
    assert!(matches!(
        first.next_timeout(Duration::from_secs(1)),
        Some(ApiEvent::MessageAccepted { .. })
    ));
    for event in expected {
        assert_eq!(second.next_timeout(Duration::from_secs(1)), Some(event));
    }
}
