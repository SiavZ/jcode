// Purpose: Check event buffer reuse and processing metadata across tool events, attachments and runtime replacement.
// Invariants: Release capacity above 64 KiB, preserve wire bytes and ignore stale runtimes and mismatched tool completions.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_metadata_tests.rs
// ├── crates/jcode-app-core/src/server/connection_metadata.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::{ConnectionMetadata, ServerEvent};
use serde_json::json;

#[test]
fn writer_buffer_retains_64kib_and_releases_larger_capacity() {
    for capacity in [0, 1024, 64 * 1024, 64 * 1024 + 1, 128 * 1024] {
        let mut buffer = Vec::with_capacity(capacity);
        buffer.extend_from_slice(b"written");
        let actual_capacity = buffer.capacity();
        let pointer = buffer.as_ptr();
        super::release_large_event_buffer(&mut buffer);
        if actual_capacity > 64 * 1024 {
            assert_eq!(buffer.capacity(), 0);
            assert!(buffer.is_empty());
        } else {
            assert_eq!(buffer.capacity(), actual_capacity);
            assert_eq!(buffer.as_ptr(), pointer);
            assert_eq!(buffer, b"written");
        }
    }
}

#[tokio::test]
async fn writer_reused_buffer_preserves_sequential_wire_bytes() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut events = fixtures();
    events.push(ServerEvent::TextDelta {
        text: "large".repeat(20_000),
    });
    events.push(wrapped(ServerEvent::TextDelta {
        text: "after large\n☃".into(),
    }));
    events.push(ServerEvent::Done { id: 99 });
    let expected: String = events.iter().map(crate::protocol::encode_event).collect();
    // A small transport forces partial writes, exercising write_all with the
    // same borrowed buffer until the entire event has been delivered.
    let (mut writer, mut reader) = tokio::io::duplex(17);
    let sender = tokio::spawn(async move {
        let mut buffer = Vec::new();
        for event in events {
            crate::protocol::encode_event_into(&event, &mut buffer);
            writer.write_all(&buffer).await.unwrap();
            super::release_large_event_buffer(&mut buffer);
            assert!(buffer.capacity() <= 64 * 1024);
        }
    });
    let mut actual = Vec::new();
    reader.read_to_end(&mut actual).await.unwrap();
    sender.await.unwrap();
    assert_eq!(actual, expected.as_bytes());
}

fn fixtures() -> Vec<ServerEvent> {
    [
        json!({"type":"turn_started", "identity":{"runtime_generation":"generation", "turn_id":1}}),
        json!({"type":"tool_start", "id":"a", "name":"bash"}),
        json!({"type":"tool_start", "id":"b", "name":""}),
        json!({"type":"tool_done", "id":"unrelated", "name":"other", "output":"", "error":null}),
        json!({"type":"done", "id":1}),
        json!({"type":"error", "id":1, "message":"failure"}),
        json!({"type":"interrupted"}),
        json!({"type":"text_delta", "text":"hello"}),
        json!({"type":"text_done"}),
        json!({"type":"reasoning_delta", "text":"thinking"}),
        json!({"type":"reasoning_done"}),
        json!({"type":"tool_exec", "id":"a", "name":"bash"}),
        json!({"type":"tool_input", "id":"a", "delta":"{}"}),
        json!({"type":"message_end"}),
        json!({"type":"ack", "id":1}),
        json!({"type":"retry_rollback", "attempt":1, "max":3}),
    ]
    .into_iter()
    .map(|value| serde_json::from_value(value).unwrap())
    .collect()
}

fn wrapped(event: ServerEvent) -> ServerEvent {
    serde_json::from_value(json!({
        "type":"turn_event",
        "identity":{"runtime_generation":"generation", "turn_id":1},
        "event":event,
    }))
    .unwrap()
}

fn tool_done(id: &str) -> ServerEvent {
    ServerEvent::ToolDone {
        id: id.into(),
        name: "bash".into(),
        output: String::new(),
        error: None,
    }
}

#[test]
fn metadata_keeps_tool_until_matching_tool_or_turn_finishes() {
    let events = fixtures();
    let mut metadata = ConnectionMetadata::default();
    assert_eq!(metadata.observe(&events[0]), Some((true, None)));
    let start = wrapped(events[1].clone());
    assert_eq!(metadata.observe(&start), Some((true, Some("bash"))));

    // Control replies may even reuse the turn number as their request ID.
    for event in &events[3..] {
        assert_eq!(metadata.observe(event), None, "{event:?}");
    }
    for event in [
        tool_done("a"),
        wrapped(tool_done("b")),
        wrapped(wrapped(tool_done("a"))),
        wrapped(events[0].clone()),
    ] {
        assert_eq!(metadata.observe(&event), None, "{event:?}");
    }
    for terminal in &events[4..7] {
        let mut stale = wrapped(terminal.clone());
        let ServerEvent::TurnEvent { identity, .. } = &mut stale else {
            unreachable!()
        };
        identity.turn_id += 1;
        assert_eq!(metadata.observe(&stale), None);
        let ServerEvent::TurnEvent { identity, .. } = &mut stale else {
            unreachable!()
        };
        identity.turn_id = 1;
        identity.runtime_generation = "prior".into();
        assert_eq!(metadata.observe(&stale), None);
    }
    assert_eq!(
        metadata.observe(&wrapped(tool_done("a"))),
        Some((true, None))
    );
    for terminal in &events[4..7] {
        metadata.observe(&events[0]);
        metadata.observe(&start);
        assert_eq!(
            metadata.observe(&wrapped(terminal.clone())),
            Some((false, None))
        );
        assert_eq!(metadata.observe(&start), None, "late event reopened a turn");
    }
}

#[test]
fn metadata_tracks_manual_tools_and_mid_turn_attachments() {
    let events = fixtures();
    let mut metadata = ConnectionMetadata::default();
    assert_eq!(metadata.observe(&events[1]), Some((true, Some("bash"))));
    assert_eq!(metadata.observe(&events[4]), None);
    assert_eq!(metadata.observe(&tool_done("a")), Some((false, None)));

    let mut takeover = ConnectionMetadata::default();
    assert_eq!(
        takeover.observe(&wrapped(events[1].clone())),
        Some((true, Some("bash")))
    );
    assert_eq!(
        takeover.observe(&wrapped(events[4].clone())),
        Some((false, None))
    );

    let attached = ServerEvent::TurnState {
        session_id: "attached".into(),
        runtime_generation: "generation".into(),
        turn_id: Some(1),
        latest_turn_id: 1,
    };
    assert_eq!(metadata.observe(&attached), Some((true, None)));
    assert_eq!(
        metadata.observe(&wrapped(events[1].clone())),
        Some((true, Some("bash")))
    );
    assert_eq!(metadata.observe(&attached), None);
    assert_eq!(
        metadata.observe(&wrapped(tool_done("a"))),
        Some((true, None))
    );
}

#[test]
fn metadata_follows_takeover_and_rejects_late_events_from_either_runtime() {
    let events = fixtures();
    let mut metadata = ConnectionMetadata::default();
    let done = wrapped(events[4].clone());
    assert_eq!(
        metadata.observe_attached(&done, "generation"),
        Some((false, None))
    );
    let mut next = done.clone();
    let ServerEvent::TurnEvent { identity, .. } = &mut next else {
        unreachable!()
    };
    identity.runtime_generation = "target".into();
    assert_eq!(metadata.observe_attached(&next, "generation"), None);
    for reply in &events[4..7] {
        assert!(!ConnectionMetadata::relevant(reply));
    }
    assert_eq!(
        metadata.observe_attached(&next, "target"),
        Some((false, None))
    );
    assert_eq!(metadata.observe_attached(&done, "target"), None);
    assert_eq!(metadata.observe_attached(&next, "target"), None);
}

#[test]
fn metadata_lock_eligibility_for_1000_text_events_is_zero() {
    for wrap in [false, true] {
        let events: Vec<_> = (0..1000)
            .map(|index| {
                let event = ServerEvent::TextDelta {
                    text: index.to_string(),
                };
                if wrap { wrapped(event) } else { event }
            })
            .collect();
        let new_lock_count = events
            .iter()
            .filter(|event| ConnectionMetadata::relevant(event))
            .count();
        assert_eq!(new_lock_count, 0);
    }
}
