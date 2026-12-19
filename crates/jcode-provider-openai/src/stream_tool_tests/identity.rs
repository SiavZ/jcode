// Purpose: Simulate changing item IDs, missing aliases and interleaved indexed function and custom calls.
// Invariants: Keep distinct output indices independent and deduplicate completed snapshots across late aliases.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/stream_tool_tests/identity.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-provider-openai/src/stream_tool_tests.rs
// └── external: serde_json [test]
use super::*;

// Match the Copilot Responses shape: every event has a fresh item ID, while
// output_index is stable and call_id is supplied only on item events.
fn assert_any_delta(stream: &mut OpenAIResponsesStream, expected: &str) {
    let event = next(stream);
    assert!(
        matches!(&event, StreamEvent::ToolInputDeltaFor { delta, .. } if delta == expected),
        "expected delta {expected:?}, got {event:?}"
    );
}

fn assert_any_end(stream: &mut OpenAIResponsesStream) {
    let event = next(stream);
    assert!(
        matches!(event, StreamEvent::ToolUseEndFor { .. }),
        "expected tool end, got {event:?}"
    );
}

fn indexed_item(tx: &Sender, index: u64, id: &str, custom: bool, complete: bool, input: &str) {
    let mut item = json!({
        "type": if custom { "custom_tool_call" } else { "function_call" },
        "id": id, "call_id": format!("call_{index}"),
        "name": if custom { "apply_patch" } else { "read" },
    });
    item[if custom { "input" } else { "arguments" }] = json!(input);
    send(
        tx,
        json!({
            "type": if complete { "response.output_item.done" } else { "response.output_item.added" },
            "output_index": index, "item": item,
        }),
    );
}

fn indexed_arguments(tx: &Sender, index: u64, id: &str, custom: bool, complete: bool, input: &str) {
    let kind = if custom {
        "custom_tool_call_input"
    } else {
        "function_call_arguments"
    };
    let mut event = json!({
        "type": format!("response.{kind}.{}", if complete { "done" } else { "delta" }),
        "output_index": index, "item_id": id,
    });
    event[if !complete {
        "delta"
    } else if custom {
        "input"
    } else {
        "arguments"
    }] = json!(input);
    send(tx, event);
}

#[test]
fn unstable_item_ids_stream_incrementally_and_deduplicate_done_snapshots() {
    for custom in [false, true] {
        for item_done_only in [false, true] {
            let (tx, mut stream) = stream();
            let name = if custom { "apply_patch" } else { "read" };
            let fragments = if custom {
                vec!["*** Begin Patch\n", "*** End", " Patch"]
            } else {
                vec!["{\"path\":", "\"文档", "\"}"]
            };
            let full = fragments.concat();
            indexed_item(&tx, 0, "added", custom, false, "");
            assert_start(&mut stream, "0", name);
            idle(&mut stream);
            for (i, fragment) in fragments[..2].iter().enumerate() {
                indexed_arguments(&tx, 0, &format!("delta_{i}"), custom, false, fragment);
                assert_any_delta(&mut stream, fragment);
                idle(&mut stream);
            }
            if item_done_only {
                indexed_item(&tx, 0, "item_done", custom, true, &full);
            } else {
                indexed_arguments(&tx, 0, "arguments_done", custom, true, &full);
            }
            assert_any_delta(&mut stream, fragments[2]);
            assert_any_end(&mut stream);
            indexed_item(&tx, 0, "another_item_done", custom, true, &full);
            indexed_arguments(&tx, 0, "another_arguments_done", custom, true, &full);
            idle(&mut stream);
            assert!(stream.streaming_tool_calls.is_empty());
        }
    }
}

#[test]
fn unstable_item_ids_keep_interleaved_calls_separate() {
    let (tx, mut stream) = stream();
    indexed_item(&tx, 0, "a_added", false, false, "");
    assert_start(&mut stream, "0", "read");
    indexed_arguments(&tx, 0, "a_delta", false, false, "{");
    assert_any_delta(&mut stream, "{");
    indexed_item(&tx, 1, "b_added", true, false, "");
    assert_start(&mut stream, "1", "apply_patch");
    indexed_arguments(&tx, 1, "b_delta", true, false, "*** Begin Patch\n");
    assert_delta(&mut stream, "1", "*** Begin Patch\n");
    indexed_arguments(
        &tx,
        1,
        "b_done",
        true,
        true,
        "*** Begin Patch\n*** End Patch",
    );
    assert_delta(&mut stream, "1", "*** End Patch");
    assert_end(&mut stream, "1");
    indexed_item(
        &tx,
        1,
        "b_item_done",
        true,
        true,
        "*** Begin Patch\n*** End Patch",
    );
    idle(&mut stream);
    indexed_item(&tx, 0, "a_item_done", false, true, "{}");
    assert_delta(&mut stream, "0", "}");
    assert_end(&mut stream, "0");
    indexed_item(&tx, 0, "a_duplicate", false, true, "{}");
    indexed_item(
        &tx,
        1,
        "b_duplicate",
        true,
        true,
        "*** Begin Patch\n*** End Patch",
    );
    idle(&mut stream);
    assert!(stream.streaming_tool_calls.is_empty());
}

#[test]
fn call_id_alias_finishes_call_and_deduplicates_without_output_index() {
    let (tx, mut stream) = stream();
    added(&tx, "a", "read");
    assert_start(&mut stream, "a", "read");
    delta(&tx, "a", "{");
    assert_any_delta(&mut stream, "{");
    for id in ["new", "newer"] {
        send(
            &tx,
            json!({"type":"response.output_item.done", "item":{
                "type":"function_call", "id":id, "call_id":"call_a", "name":"read", "arguments":"{}"
            }}),
        );
        if id == "new" {
            assert_any_delta(&mut stream, "}");
            assert_any_end(&mut stream);
        }
        idle(&mut stream);
    }
}

#[test]
fn item_id_alias_handles_output_index_appearing_after_start() {
    let (tx, mut stream) = stream();
    added(&tx, "a", "read");
    assert_start(&mut stream, "a", "read");
    indexed_arguments(&tx, 2, "a", false, false, "{");
    assert_any_delta(&mut stream, "{");
    indexed_arguments(&tx, 2, "changed", false, true, "{}");
    assert_any_delta(&mut stream, "}");
    assert_any_end(&mut stream);
    done(&tx, "a", "{}");
    idle(&mut stream);
}

#[test]
fn indexed_call_preserves_item_id_fallback_without_call_id() {
    let (tx, mut stream) = stream();
    send(
        &tx,
        json!({"type":"response.output_item.added", "output_index":0, "item":{
            "type":"function_call", "id":"original", "name":"read", "arguments":""
        }}),
    );
    assert!(
        matches!(next(&mut stream), StreamEvent::ToolUseStart { id, name }
        if id == "original" && name == "read")
    );
    indexed_arguments(&tx, 0, "changed", false, false, "{");
    assert_any_delta(&mut stream, "{");
    indexed_arguments(&tx, 0, "changed_again", false, true, "{}");
    assert_any_delta(&mut stream, "}");
    assert_any_end(&mut stream);
    idle(&mut stream);
}

#[test]
fn blank_identities_do_not_merge_distinct_indexed_calls() {
    for blank in ["", " \t "] {
        for interleaved in [false, true] {
            for item_id in [None, Some(blank), Some("present")] {
                let (tx, mut stream) = stream();
                let add = |index: u64| {
                    let mut item = json!({"type":"function_call", "call_id":blank,
                        "name":"read", "arguments":""});
                    if let Some(id) = item_id {
                        item["id"] = json!(if id == "present" {
                            format!("item_{index}")
                        } else {
                            id.to_string()
                        });
                    }
                    send(
                        &tx,
                        json!({"type":"response.output_item.added", "output_index":index, "item":item}),
                    );
                };
                let finish = |index: u64| {
                    send(
                        &tx,
                        json!({"type":"response.function_call_arguments.done",
                        "output_index":index, "item_id":blank, "call_id":blank, "arguments":"{}"}),
                    );
                };
                let start_id = |stream: &mut OpenAIResponsesStream| match next(stream) {
                    StreamEvent::ToolUseStart { id, name } => {
                        assert_eq!(name, "read");
                        assert!(!id.trim().is_empty());
                        id
                    }
                    event => panic!("expected distinct tool start, got {event:?}"),
                };
                let finished = |stream: &mut OpenAIResponsesStream, expected: &str| {
                    assert!(matches!(next(stream),
                        StreamEvent::ToolInputDeltaFor { id, delta } if id == expected && delta == "{}"));
                    assert!(matches!(next(stream),
                        StreamEvent::ToolUseEndFor { id } if id == expected));
                };
                add(0);
                let first_id = start_id(&mut stream);
                let second_id = if interleaved {
                    add(1);
                    let second_id = start_id(&mut stream);
                    finish(1);
                    finished(&mut stream, &second_id);
                    idle(&mut stream);
                    finish(0);
                    finished(&mut stream, &first_id);
                    second_id
                } else {
                    finish(0);
                    finished(&mut stream, &first_id);
                    add(1);
                    let second_id = start_id(&mut stream);
                    finish(1);
                    finished(&mut stream, &second_id);
                    second_id
                };
                assert_ne!(first_id, second_id);
                if item_id == Some("present") {
                    assert_eq!(first_id, "item_0");
                    assert_eq!(second_id, "item_1");
                }
                idle(&mut stream);
                assert!(stream.streaming_tool_calls.is_empty());
            }
        }
    }
}

#[test]
fn blank_snapshot_call_id_does_not_replace_buffered_stable_id() {
    let (tx, mut stream) = stream();
    indexed_item(&tx, 0, "a", false, false, "");
    assert_start(&mut stream, "0", "read");
    indexed_item(&tx, 1, "b", false, false, "");
    assert_start(&mut stream, "1", "read");
    send(
        &tx,
        json!({"type":"response.output_item.done", "output_index":1, "item":{
            "type":"function_call", "id":"b_done", "call_id":" \t ", "name":"read", "arguments":"{}"
        }}),
    );
    // The blank snapshot call_id must not replace the stable streamed id.
    assert_delta(&mut stream, "1", "{}");
    assert_end(&mut stream, "1");
    idle(&mut stream);
    indexed_arguments(&tx, 0, "a_done", false, true, "{}");
    assert_delta(&mut stream, "0", "{}");
    assert_end(&mut stream, "0");
    idle(&mut stream);
}
