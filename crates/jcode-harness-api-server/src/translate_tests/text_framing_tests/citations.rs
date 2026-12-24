// Purpose: Test text replacements that add citations after a message was streamed.
// Invariants: A correction keeps the message identity.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/text_framing_tests/citations.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn citation_suffix_replacements_preserve_messages_across_native_search_and_retry() {
    let mut state = state_with_session();
    let first = state.legacy_event_to_api(&json!({"type":"text_delta","text":"Checking sources."}));
    let ApiEvent::TextDelta {
        message_id: Some(first_id),
        ..
    } = &first[0].event
    else {
        panic!("missing first message id")
    };
    state.legacy_event_to_api(&json!({"type":"text_done"}));
    state.legacy_event_to_api(&json!({"type":"tool_start","id":"ws_1","name":"web_search"}));
    state.legacy_event_to_api(&json!({"type":"tool_exec","id":"ws_1","name":"web_search"}));
    state.legacy_event_to_api(
        &json!({"type":"tool_done","id":"ws_1","name":"web_search","output":"Rust documentation"}),
    );

    let mut corrected_ids = Vec::new();
    let mut corrected_texts = Vec::new();
    for (raw, corrected) in [
        (
            "Install Rust. RAW_A",
            "Install Rust. [Rust](https://www.rust-lang.org/tools/install)",
        ),
        (
            "Read docs. RAW_B",
            "Read docs. [Docs](https://doc.rust-lang.org/)",
        ),
    ] {
        let delta = state.legacy_event_to_api(&json!({"type":"text_delta","text":raw}));
        let ApiEvent::TextDelta {
            message_id: Some(id),
            ..
        } = &delta[0].event
        else {
            panic!("missing citation message id")
        };
        assert_ne!(id, first_id);
        assert!(!corrected_ids.contains(id));
        let replacement = state.legacy_event_to_api(&json!({
            "type":"text_suffix_replace","old_text":raw,"new_text":corrected
        }));
        assert!(matches!(replacement.as_slice(), [ServerFrame {
            event: ApiEvent::TextReplace { session_id, message_id: Some(next), text, .. }, ..
        }] if session_id == "s1" && next == id && text == corrected));
        let done = state.legacy_event_to_api(&json!({"type":"text_done"}));
        assert!(matches!(done.as_slice(), [ServerFrame {
            event: ApiEvent::TextDone { message_id: Some(next), .. }, ..
        }] if next == id));
        corrected_ids.push(id.clone());
        corrected_texts.push(corrected.to_string());
    }
    assert_eq!(state.text_attempt.len(), 3);
    assert_eq!(state.text_attempt[0].1, "Checking sources.");
    for (index, text) in corrected_texts.iter().enumerate() {
        assert_eq!(&state.text_attempt[index + 1].1, text);
        assert!(state.text_attempt[index + 1].2);
    }
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"message_end"}))
            .is_empty()
    );

    // Corrections retain the attempt ledger so a failed request retracts every
    // completed message under its original correlation id, not just the last.
    let rollback = state.legacy_event_to_api(&json!({"type":"retry_rollback","attempt":2,"max":3}));
    assert_eq!(rollback.len(), 3);
    for (frame, id) in rollback
        .iter()
        .zip(std::iter::once(first_id).chain(corrected_ids.iter()))
    {
        assert!(matches!(&frame.event, ApiEvent::TextReplace {
            message_id: Some(next), text, ..
        } if next == id && text.is_empty()));
    }
    assert!(state.text_attempt.is_empty());
    let retry = state.legacy_event_to_api(&json!({"type":"text_delta","text":"Retried answer"}));
    assert!(matches!(&retry[0].event, ApiEvent::TextDelta {
        message_id: Some(next), ..
    } if next != first_id && !corrected_ids.contains(next)));
}

#[test]
fn citation_suffix_replacement_preserves_unicode_prefix_and_accepts_empty_retraction() {
    let mut state = state_with_session();
    state.legacy_event_to_api(&json!({"type":"text_delta","text":"Préface 🦀. "}));
    let delta = state.legacy_event_to_api(&json!({"type":"text_delta","text":"日本語 RAW"}));
    let ApiEvent::TextDelta { message_id, .. } = &delta[0].event else {
        panic!("missing text delta")
    };
    let corrected = state.legacy_event_to_api(&json!({
        "type":"text_suffix_replace","old_text":"日本語 RAW","new_text":"日本語 [source](https://example.com/)"
    }));
    assert!(matches!(corrected.as_slice(), [ServerFrame {
        event: ApiEvent::TextReplace { message_id: next, text, .. }, ..
    }] if next == message_id && text == "Préface 🦀. 日本語 [source](https://example.com/)"));
    assert!(
        state
            .legacy_event_to_api(&json!({
                "type":"text_suffix_replace","old_text":"日本語 [source](https://example.com/)",
                "new_text":"日本語 [source](https://example.com/)"
            }))
            .is_empty()
    );
    let retracted = state.legacy_event_to_api(&json!({
        "type":"text_suffix_replace","old_text":"Préface 🦀. 日本語 [source](https://example.com/)","new_text":""
    }));
    assert!(matches!(retracted.as_slice(), [ServerFrame {
        event: ApiEvent::TextReplace { message_id: next, text, .. }, ..
    }] if next == message_id && text.is_empty()));
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"text_done"}))
            .is_empty()
    );
}

#[test]
fn citation_suffix_replacement_ignores_malformed_mismatched_and_closed_messages() {
    let mut state = state_with_session();
    let correction = json!({"type":"text_suffix_replace","old_text":"raw","new_text":"corrected"});
    assert!(state.legacy_event_to_api(&correction).is_empty());
    assert!(state.text_attempt.is_empty());
    state.legacy_event_to_api(&json!({"type":"text_delta","text":"raw"}));
    state.legacy_event_to_api(&json!({"type":"text_done"}));
    assert!(state.legacy_event_to_api(&correction).is_empty());
    state.legacy_event_to_api(&json!({"type":"text_delta","text":"current answer"}));
    // A matching earlier message must never be selected over the active one.
    for event in [
        correction,
        json!({"type":"text_suffix_replace","old_text":"","new_text":"injected"}),
        json!({"type":"text_suffix_replace","old_text":"current","new_text":"wrong"}),
        json!({"type":"text_suffix_replace","old_text":null,"new_text":"wrong"}),
        json!({"type":"text_suffix_replace","old_text":"current answer"}),
        json!({"type":"text_suffix_replace","old_text":"current answer","new_text":7}),
    ] {
        assert!(state.legacy_event_to_api(&event).is_empty());
        assert_eq!(state.text_attempt[0].1, "raw");
        assert_eq!(state.text_attempt[1].1, "current answer");
    }
    state.legacy_event_to_api(&json!({"type":"message_end"}));
    assert!(
        state
            .legacy_event_to_api(&json!({
                "type":"text_suffix_replace","old_text":"current answer","new_text":"wrong"
            }))
            .is_empty()
    );
    assert_eq!(state.text_attempt[1].1, "current answer");
    state.legacy_event_to_api(&json!({"type":"kv_cache_request"}));
    assert!(
        state
            .legacy_event_to_api(&json!({
                "type":"text_suffix_replace","old_text":"","new_text":"phantom"
            }))
            .is_empty()
    );
    assert!(state.text_attempt.is_empty());
}
