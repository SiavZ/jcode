use super::*;
use crate::protocol::{ServerEvent, TurnIdentity};

fn envelope(event: ServerEvent) -> ServerEvent {
    ServerEvent::TurnEvent {
        identity: TurnIdentity {
            runtime_generation: "runtime-test".into(),
            turn_id: 7,
        },
        event: Box::new(event),
        usage_recovery: None,
    }
}

#[test]
fn ndjson_preserves_wrapped_text_tool_and_error_payloads() {
    for event in [
        ServerEvent::TextDelta {
            text: "hello".into(),
        },
        ServerEvent::ToolStart {
            id: "tool-1".into(),
            name: "read".into(),
        },
        ServerEvent::Interrupted,
        ServerEvent::Error {
            server_resumes: false,
            id: 9,
            message: "failure".into(),
            retry_after_secs: None,
        },
    ] {
        let mut plain = Vec::new();
        let mut wrapped = Vec::new();
        let mut plain_state = NdjsonRunState::default();
        let mut wrapped_state = NdjsonRunState::default();
        emit_ndjson_event(&mut plain, &mut plain_state, event.clone()).unwrap();
        emit_ndjson_event(&mut wrapped, &mut wrapped_state, envelope(envelope(event))).unwrap();
        assert!(!plain.is_empty());
        assert_eq!(wrapped, plain);
        assert_eq!(wrapped_state.text, plain_state.text);
    }
}

#[test]
fn ndjson_rolls_back_only_the_unfinished_provider_message() {
    use ServerEvent::*;
    let mut state = NdjsonRunState::default();
    let mut output = Vec::new();
    let delta = |text: &str| TextDelta { text: text.into() };
    for event in [
        delta("kept"),
        MessageEnd {
            stop_reason: Some("tool_use".into()),
        },
        TextSuffixReplace {
            old_text: "kept".into(),
            new_text: "✅ ".into(),
        },
        delta("partial"),
        ToolStart {
            id: "tool-1".into(),
            name: "read".into(),
        },
        envelope(RetryRollback { attempt: 1, max: 3 }),
        delta("bad"),
        RetryRollback { attempt: 2, max: 3 },
        delta("replay"),
        TextSuffixReplace {
            old_text: "play".into(),
            new_text: "covered".into(),
        },
    ] {
        emit_ndjson_event(&mut output, &mut state, event).unwrap();
    }
    assert_eq!(state.text, "✅ recovered");
    let events: Vec<serde_json::Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events[3]["text"], "partial");
    assert_eq!(events[4]["type"], "tool_start");
    assert_eq!(
        events[5],
        serde_json::json!({"type": "retry_rollback", "attempt": 1, "max": 3})
    );
    assert_eq!(events[7]["attempt"], 2);
    assert_eq!(events[8]["text"], "replay");
}

#[test]
fn ndjson_text_replacement_stays_within_the_retry_attempt() {
    use ServerEvent::*;
    let mut state = NdjsonRunState::default();
    for event in [
        TextDelta { text: "前".into() },
        MessageEnd { stop_reason: None },
        TextDelta {
            text: "partial".into(),
        },
        TextReplace { text: "a".into() },
        TextSuffixReplace {
            old_text: "前a".into(),
            new_text: "stale".into(),
        },
    ] {
        emit_ndjson_event(&mut std::io::sink(), &mut state, event).unwrap();
    }
    assert_eq!(state.text, "前a");
}

#[test]
fn unwrap_preserves_terminal_request_id_and_legacy_events() {
    assert!(matches!(
        unwrap_turn_event(envelope(envelope(ServerEvent::Done { id: 42 }))),
        ServerEvent::Done { id: 42 }
    ));
    assert!(matches!(
        unwrap_turn_event(ServerEvent::Done { id: 43 }),
        ServerEvent::Done { id: 43 }
    ));
}
