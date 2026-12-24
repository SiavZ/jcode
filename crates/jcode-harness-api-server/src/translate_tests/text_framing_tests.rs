// Purpose: Test text deltas, message boundaries and retry rollback.
// Invariants: Corrections preserve message identity and completed text is retracted only within its provider attempt.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/text_framing_tests.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests/citations.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]

use super::*;

#[path = "text_framing_tests/citations.rs"]
mod citations;

#[test]
fn text_framing_preserves_chunks_and_reasoning_then_separates_messages() {
    let mut state = state_with_session();
    let first = state.legacy_event_to_api(&json!({"type":"text_delta","text":"The cause is "}));
    let ApiEvent::TextDelta {
        message_id: Some(id),
        ..
    } = &first[0].event
    else {
        panic!("missing id")
    };
    state.legacy_event_to_api(&json!({"type":"reasoning_delta","text":"thinking"}));
    state.legacy_event_to_api(&json!({"type":"reasoning_done"}));
    let second = state.legacy_event_to_api(&json!({"type":"text_delta","text":"the retry loop."}));
    assert!(
        matches!(&second[0].event, ApiEvent::TextDelta { message_id: Some(next), .. } if next == id)
    );
    let end = state.legacy_event_to_api(&json!({"type":"text_done"}));
    assert!(
        matches!(&end[0].event, ApiEvent::TextDone { message_id: Some(next), .. } if next == id)
    );
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"text_done"}))
            .is_empty()
    );
    let next = state.legacy_event_to_api(&json!({"type":"text_delta","text":"Another message"}));
    assert!(
        matches!(&next[0].event, ApiEvent::TextDelta { message_id: Some(next), .. } if next != id)
    );
    assert!(matches!(
        &state.legacy_event_to_api(&json!({"type":"message_end"}))[0].event,
        ApiEvent::TextDone { .. }
    ));
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"message_end"}))
            .is_empty()
    );
    assert!(matches!(
        state
            .legacy_event_to_api(&json!({"type":"done","id":0}))
            .as_slice(),
        [ServerFrame {
            event: ApiEvent::TurnDone { .. },
            ..
        }]
    ));
}

#[test]
fn provider_native_web_search_reaches_sdk_as_tool_events_without_tool_call() {
    // The agent renders a provider-executed search (Anthropic `srvtoolu_*`,
    // OpenAI `ws_*`) as a normal tool row. SDK clients must see the full
    // start/input/exec/done sequence and never a `tool_call` to answer.
    let mut state = state_with_session();
    let mut frames = Vec::new();
    for event in [
        json!({"type":"tool_start","id":"srvtoolu_1","name":"web_search"}),
        json!({"type":"tool_input","id":"srvtoolu_1","delta":"{\"query\":\"rust news\"}"}),
        json!({"type":"tool_exec","id":"srvtoolu_1","name":"web_search"}),
        json!({"type":"tool_done","id":"srvtoolu_1","name":"web_search",
            "output":"Rust Blog - https://blog.rust-lang.org/"}),
    ] {
        frames.extend(state.legacy_event_to_api(&event));
    }
    let events: Vec<_> = frames.iter().map(|frame| &frame.event).collect();
    assert!(matches!(
        events.as_slice(),
        [
            ApiEvent::ToolStart { call_id: a, name: n1, .. },
            ApiEvent::ToolInputDelta { call_id: b, delta, .. },
            ApiEvent::ToolExec { call_id: c, .. },
            ApiEvent::ToolDone { call_id: d, name: n2, output, error: None, .. },
        ] if [a, b, c, d].iter().all(|id| *id == "srvtoolu_1")
            && n1 == "web_search" && n2 == "web_search"
            && delta.contains("rust news")
            && output.contains("https://blog.rust-lang.org/")
    ));
}

#[test]
fn provider_native_web_search_history_keeps_tool_inputs_and_status() {
    let mut session = jcode_base::session::Session::create(None, None);
    // Also accept imported history with timing snapshots. These must neither
    // replace a final query nor create an extra tool result.
    session.messages = serde_json::from_value(json!([
        {"id":"response","role":"assistant","content":[
            {"type":"provider_native","provider":"openai","item":{
                "type":"web_search_call","status":"in_progress","id":"ws_a",
                "action":{"queries":["draft"],"intent":"Check releases"}
            }},
            {"type":"provider_native","provider":"openai","item":{
                "type":"web_search_call","status":"searching","id":"ws_a"
            }},
            {"type":"provider_native","provider":"openai","item":{
                "type":"web_search_call","status":"completed","id":"ws_a",
                "action":{"type":"search","query":"rust news"}
            }},
            {"type":"provider_native","provider":"openai","item":{
                "type":"web_search_call","status":"completed","id":"ws_b",
                "action":{"type":"find_in_page","url":"https://example.org/","pattern":"edition"}
            }}
        ]}
    ]))
    .unwrap();
    let rows: Vec<_> = jcode_base::session::render_messages(&session)
        .into_iter()
        .map(|row| jcode_base::protocol::HistoryMessage {
            role: row.role,
            content: row.content,
            tool_calls: None,
            tool_data: row.tool_data,
            response_stats: row.response_stats,
        })
        .collect();
    let mut state = state_with_session();
    let requests = state.api_request_to_legacy(&json!({"req":"get_history", "id":1}));
    let Outbound::Legacy(request) = &requests[0] else {
        panic!("expected history request")
    };
    let frames = state.legacy_event_to_api(&json!({"type":"history", "id":request["id"],
        "messages":rows,"activity":{"is_processing":false}}));
    let ApiEvent::History { messages, .. } = &frames[0].event else {
        panic!("expected history")
    };
    assert_eq!(messages.len(), 2);
    let search = messages[0].tool.as_ref().unwrap();
    assert_eq!(search.id, "ws_a");
    assert_eq!(
        search.input,
        json!({"query":"rust news","intent":"Check releases"})
    );
    assert_eq!(messages[0].content, "Searched: rust news");
    let page = messages[1].tool.as_ref().unwrap();
    assert_eq!(page.id, "ws_b");
    assert_eq!(page.input["url"], "https://example.org/");
    assert_eq!(page.input["pattern"], "edition");
    assert!(page.input.get("intent").is_none());
    assert!(matches!(&frames[1].event, ApiEvent::SessionStatus { status, .. } if status == "idle"));
}

#[test]
fn text_framing_tools_and_turn_fallback_close_once_without_phantom_messages() {
    let mut state = state_with_session();
    state.legacy_event_to_api(&json!({"type":"text_delta","text":"Checking"}));
    let tool = state.legacy_event_to_api(&json!({"type":"tool_start","id":"t","name":"read"}));
    assert!(matches!(
        tool.as_slice(),
        [ServerFrame {
            event: ApiEvent::ToolStart { .. },
            ..
        }]
    ));
    // A text content block after streamed tool arguments is still the same
    // assistant message. Only execution forces a fallback boundary.
    state.legacy_event_to_api(&json!({"type":"text_delta","text":" logs"}));
    let exec = state.legacy_event_to_api(&json!({"type":"tool_exec","id":"t","name":"read"}));
    assert!(matches!(
        exec.as_slice(),
        [
            ServerFrame {
                event: ApiEvent::TextDone { .. },
                ..
            },
            ServerFrame {
                event: ApiEvent::ToolExec { .. },
                ..
            }
        ]
    ));
    assert_eq!(
        state
            .legacy_event_to_api(&json!({"type":"tool_exec","id":"t2","name":"read"}))
            .len(),
        1
    );
    state.legacy_event_to_api(&json!({"type":"message_end"}));
    state.legacy_event_to_api(&json!({"type":"text_delta","text":"Answer"}));
    let end = state.legacy_event_to_api(&json!({"type":"done","id":0}));
    assert!(matches!(
        end.as_slice(),
        [
            ServerFrame {
                event: ApiEvent::TextDone { .. },
                ..
            },
            ServerFrame {
                event: ApiEvent::TurnDone { .. },
                ..
            }
        ]
    ));
    state.legacy_event_to_api(&json!({"type":"reasoning_delta","text":"thinking only"}));
    state.legacy_event_to_api(&json!({"type":"text_delta","text":""}));
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"message_end"}))
            .is_empty()
    );
    assert_eq!(
        state
            .legacy_event_to_api(&json!({"type":"done","id":0}))
            .len(),
        1
    );
}

#[test]
fn text_retry_retracts_completed_and_live_messages_and_late_replacements_keep_ids() {
    let mut state = state_with_session();
    state.legacy_event_to_api(&json!({"type":"text_delta","text":"first"}));
    state.legacy_event_to_api(&json!({"type":"text_done"}));
    state.legacy_event_to_api(&json!({"type":"text_delta","text":"second"}));
    let rollback = state.legacy_event_to_api(&json!({"type":"retry_rollback","attempt":2,"max":3}));
    assert_eq!(rollback.len(), 2);
    assert!(rollback.iter().all(|frame| matches!(&frame.event, ApiEvent::TextReplace { text, message_id: Some(_), .. } if text.is_empty())));
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"text_done"}))
            .is_empty()
    );
    let retry = state.legacy_event_to_api(&json!({"type":"text_delta","text":"valid <tool>"}));
    let ApiEvent::TextDelta { message_id, .. } = &retry[0].event else {
        panic!()
    };
    state.legacy_event_to_api(&json!({"type":"message_end"}));
    let corrected = state.legacy_event_to_api(&json!({"type":"text_replace","text":"valid"}));
    assert!(
        matches!(&corrected[0].event, ApiEvent::TextReplace { message_id: id, text, .. } if id == message_id && text == "valid")
    );
}

#[test]
fn new_request_retry_does_not_retract_previous_response() {
    for activity in ["reasoning_delta", "tool_start"] {
        let mut state = state_with_session();
        state.legacy_event_to_api(&json!({"type":"text_delta","text":"Committed"}));
        state.legacy_event_to_api(&json!({"type":"message_end"}));
        assert!(
            state
                .legacy_event_to_api(&json!({"type":"kv_cache_request"}))
                .is_empty()
        );
        state.legacy_event_to_api(
            &json!({"type":activity,"text":"thinking","id":"t","name":"read"}),
        );
        assert!(
            state
                .legacy_event_to_api(&json!({"type":"retry_rollback","attempt":2,"max":3}))
                .is_empty()
        );
    }
}

#[test]
fn request_boundary_closes_provider_without_message_end_and_ids_survive_turns() {
    let mut state = state_with_session();
    let first = state.legacy_event_to_api(&json!({"type":"text_delta","text":"first"}));
    assert!(matches!(
        &state.legacy_event_to_api(&json!({"type":"kv_cache_request"}))[0].event,
        ApiEvent::TextDone { .. }
    ));
    state.legacy_event_to_api(&json!({"type":"done","id":0}));
    let next = state.legacy_event_to_api(&json!({"type":"text_delta","text":"next turn"}));
    let ApiEvent::TextDelta { message_id: a, .. } = &first[0].event else {
        panic!()
    };
    let ApiEvent::TextDelta { message_id: b, .. } = &next[0].event else {
        panic!()
    };
    assert_ne!(a, b);
}

#[test]
fn late_recovered_suffix_completes_previously_empty_or_unseen_text() {
    for partial in [false, true] {
        let mut state = state_with_session();
        if partial {
            state.legacy_event_to_api(&json!({"type":"text_delta","text":"to=fun"}));
        }
        state.legacy_event_to_api(&json!({"type":"text_replace","text":""}));
        assert!(
            state
                .legacy_event_to_api(&json!({"type":"message_end"}))
                .is_empty()
        );
        let recovered =
            state.legacy_event_to_api(&json!({"type":"text_replace","text":"Retained suffix"}));
        assert!(matches!(recovered.as_slice(), [
            ServerFrame { event: ApiEvent::TextReplace { text, message_id: Some(a), .. }, .. },
            ServerFrame { event: ApiEvent::TextDone { message_id: Some(b), .. }, .. }
        ] if text == "Retained suffix" && a == b));
        assert_eq!(
            state
                .legacy_event_to_api(&json!({"type":"tool_start","id":"t","name":"read"}))
                .len(),
            1
        );
        assert_eq!(
            state
                .legacy_event_to_api(&json!({"type":"tool_exec","id":"t","name":"read"}))
                .len(),
            1
        );
        assert!(
            state
                .legacy_event_to_api(&json!({"type":"text_done"}))
                .is_empty()
        );
    }
}

#[test]
fn tool_output_chunks_are_negotiated_unicode_safe_and_lossless() {
    let output = "\0".repeat(8191) + &"🦀".repeat(8192);
    let event = json!({"type":"tool_done","id":"parallel-2","name":"read","output":output,"error":"failed"});
    let mut state = state_with_session();
    let legacy = state.legacy_event_to_api(&event);
    assert!(
        matches!(legacy.as_slice(), [frame] if matches!(&frame.event, ApiEvent::ToolDone { output: full, .. } if full == &output))
    );
    state.supports_tool_output_delta = true;
    let frames = state.legacy_event_to_api(&event);
    let (last, deltas) = frames.split_last().unwrap();
    assert!(!deltas.is_empty());
    let mut collected = String::new();
    for frame in deltas {
        let ApiEvent::ToolOutputDelta { call_id, delta, .. } = &frame.event else {
            panic!("expected delta")
        };
        assert_eq!(call_id, "parallel-2");
        assert!(delta.len() <= 8192);
        collected.push_str(delta);
    }
    let ApiEvent::ToolDone {
        output: suffix,
        error,
        ..
    } = &last.event
    else {
        panic!("expected completion")
    };
    assert_eq!(error.as_deref(), Some("failed"));
    assert!(suffix.len() <= 8192);
    assert_eq!(collected + suffix, output);
}
