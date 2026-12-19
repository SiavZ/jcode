// Purpose: Exercise parallel tool calls, repeated stops, unstable identities, signatures and failed choices.
// Invariants: Emit starts and deltas before completion, finish each call once and discard open calls on failure.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/stream_tests/tool_calls.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// ├── crates/jcode-provider-openrouter/src/stream_tests.rs
// ├── external: bytes [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

fn assert_tool_calls_stream_before_end(repeated_stop: bool, done: bool, parallel: bool) {
    use futures::FutureExt;

    // Keep the transport open between chunks so premature tool completion
    // cannot be hidden by collecting an already-finished stream.
    let (sender, receiver) = futures::channel::mpsc::unbounded();
    let mut stream = OpenRouterStream::new(
        receiver,
        "test-model".to_string(),
        Arc::new(Mutex::new(None)),
    );
    let stop = serde_json::json!({
        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]
    });
    let send = |payload: Value| {
        sender
            .unbounded_send(Ok(Bytes::from(format!("data: {payload}\n\n"))))
            .unwrap();
    };
    let calls = if parallel { 2 } else { 1 };
    // Index-only argument fragments arrive interleaved, after the proxy's
    // first stop chunk has already followed the id/name-only delta.
    for arguments in [None, Some("{\"command\":"), Some("\"echo ok\"}")] {
        for index in 0..calls {
            let call = match arguments {
                None => serde_json::json!({
                    "index": index,
                    "id": format!("call_{index}"),
                    "function": {"name": "bash"}
                }),
                Some(arguments) => serde_json::json!({
                    "index": index,
                    "function": {"arguments": arguments}
                }),
            };
            send(serde_json::json!({"choices": [{"delta": {"tool_calls": [call]}}]}));
            if repeated_stop {
                send(stop.clone());
            }
            if let Some(fragment) = arguments {
                if fragment.starts_with('{') {
                    assert!(matches!(
                        stream.next().now_or_never(),
                        Some(Some(Ok(StreamEvent::ToolUseStart { id, name })))
                            if id == format!("call_{index}") && name == "bash"
                    ));
                }
                assert!(matches!(
                    stream.next().now_or_never(),
                    Some(Some(Ok(StreamEvent::ToolInputDeltaFor { id, delta })))
                        if id == format!("call_{index}") && delta == fragment
                ));
            }
            assert!(
                stream.next().now_or_never().is_none(),
                "must not complete before DONE/EOF"
            );
        }
    }
    let reason = if repeated_stop { "stop" } else { "tool_calls" };
    send(serde_json::json!({
        "choices": [{"delta": {}, "finish_reason": reason}]
    }));
    assert!(stream.next().now_or_never().is_none());

    // Ordinary text remains incremental while tools are streaming.
    send(serde_json::json!({"choices": [{"delta": {"content": "ready"}}]}));
    assert!(matches!(
        stream.next().now_or_never(),
        Some(Some(Ok(StreamEvent::TextDelta(text)))) if text == "ready"
    ));

    if done {
        sender
            .unbounded_send(Ok(Bytes::from_static(b"data: [DONE]\n\n")))
            .unwrap();
    } else {
        sender.close_channel();
    }
    // For [DONE], the transport is still open. Completion must not wait for
    // EOF. For EOF, there is no [DONE] and poll_next must flush the calls.
    for index in 0..calls {
        assert!(matches!(
            stream.next().now_or_never(),
            Some(Some(Ok(StreamEvent::ToolUseEndFor { id }))) if id == format!("call_{index}")
        ));
    }
    assert!(matches!(
        stream.next().now_or_never(),
        Some(Some(Ok(StreamEvent::MessageEnd { stop_reason })))
            if stop_reason.as_deref() == Some(reason)
    ));
    assert!(stream.tool_call_accumulators.is_empty());
    assert!(stream.pending.is_empty());
    // Closing the transport after [DONE] must not emit the calls or end twice.
    sender.close_channel();
    assert!(matches!(stream.next().now_or_never(), Some(None)));
}

#[test]
fn repeated_stop_chunks_preserve_tool_arguments_until_done_or_eof() {
    for done in [true, false] {
        for parallel in [false, true] {
            assert_tool_calls_stream_before_end(true, done, parallel);
        }
    }
}

#[test]
fn normal_tool_streaming_completes_at_done_or_eof() {
    for done in [true, false] {
        for parallel in [false, true] {
            assert_tool_calls_stream_before_end(false, done, parallel);
        }
    }
}

#[test]
fn parse_next_event_coalesces_repeated_tool_call_id_chunks() {
    let provider_pin = Arc::new(std::sync::Mutex::new(None));
    let mut stream =
        OpenRouterStream::new(futures::stream::empty(), "glm-5".to_string(), provider_pin);

    let chunk1 = serde_json::json!({
        "choices": [{
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "bash", "arguments": ""}
                }]
            }
        }]
    });
    let chunk2 = serde_json::json!({
        "choices": [{
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": "call_1",
                    "function": {"arguments": "{\"command\""}
                }]
            }
        }]
    });
    let chunk3 = serde_json::json!({
        "choices": [{
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": "call_1",
                    "function": {"arguments": ":\"echo ok\"}"}
                }]
            },
            "finish_reason": "tool_calls"
        }]
    });
    stream.buffer =
        format!("data: {chunk1}\n\ndata: {chunk2}\n\ndata: {chunk3}\n\ndata: [DONE]\n\n");

    let mut events = Vec::new();
    for _ in 0..8 {
        if let Some(event) = stream.parse_next_event() {
            events.push(event);
        } else {
            break;
        }
    }

    assert_eq!(events.len(), 5, "events: {events:?}");
    assert!(matches!(
        &events[0],
        StreamEvent::ToolUseStart { id, name } if id == "call_1" && name == "bash"
    ));
    assert!(matches!(
        &events[1],
        StreamEvent::ToolInputDeltaFor { id, delta } if id == "call_1" && delta == "{\"command\""
    ));
    assert!(
        matches!(&events[2], StreamEvent::ToolInputDeltaFor { id, delta } if id == "call_1" && delta == ":\"echo ok\"}")
    );
    assert!(matches!(&events[3], StreamEvent::ToolUseEndFor { id } if id == "call_1"));
    assert!(matches!(
        &events[4],
        StreamEvent::MessageEnd { stop_reason } if stop_reason.as_deref() == Some("tool_calls")
    ));
    assert!(stream.tool_call_accumulators.is_empty());
}

#[test]
fn vertex_sse_preserves_tool_call_thought_signature() {
    let mut stream = test_stream();
    let chunk = serde_json::json!({
        "choices": [{
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": "call_vertex",
                    "type": "function",
                    "function": {"name": "read", "arguments": "{\"path\":\"README.md\"}"},
                    "extra_content": {
                        "google": {"thought_signature": "AY89a1...verbatim"}
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }]
    });
    stream.buffer = format!("data: {chunk}\n\ndata: [DONE]\n\n");

    let mut events = Vec::new();
    while let Some(event) = stream.parse_next_event() {
        events.push(event);
    }

    assert!(
        matches!(
            &events[..],
            [
                StreamEvent::ToolUseStart { id, name },
                StreamEvent::ToolInputDeltaFor { id: input_id, delta: arguments },
                StreamEvent::ToolUseEndFor { id: end_id },
                StreamEvent::ToolUseSignatureFor { id: signature_id, signature },
                StreamEvent::MessageEnd { stop_reason: Some(reason) },
            ] if id == "call_vertex"
                && input_id == id && end_id == id && signature_id == id
                && name == "read"
                && arguments == "{\"path\":\"README.md\"}"
                && signature == "AY89a1...verbatim"
                && reason == "tool_calls"
        ),
        "events: {events:?}"
    );
}

#[test]
fn split_identity_and_repeated_full_name_start_once_with_the_first_arguments() {
    let mut stream = test_stream();
    for delta in [
        serde_json::json!({"function":{"name":"read_"}}),
        serde_json::json!({"id":"late-id","function":{"name":"file","arguments":""}}),
        serde_json::json!({"id":"late-id","function":{"name":"read_file"}}),
    ] {
        stream
            .tool_call_accumulators
            .apply(&delta, &mut stream.pending);
        assert!(stream.pending.is_empty());
    }
    stream.tool_call_accumulators.apply(
        &serde_json::json!({"id":"late-id","function":{"arguments":"{}"}}),
        &mut stream.pending,
    );
    assert!(
        matches!(stream.pending.pop_front(), Some(StreamEvent::ToolUseStart { id, name }) if id == "late-id" && name == "read_file")
    );
    assert!(
        matches!(stream.pending.pop_front(), Some(StreamEvent::ToolInputDeltaFor { id, delta }) if id == "late-id" && delta == "{}")
    );
    stream.flush_tool_call_accumulators();
    assert!(
        matches!(stream.pending.pop_front(), Some(StreamEvent::ToolUseEndFor { id }) if id == "late-id")
    );
    assert!(stream.pending.is_empty());
}

#[test]
fn zero_argument_calls_end_once_without_an_empty_delta() {
    let mut stream = test_stream();
    stream.tool_call_accumulators.apply(
        &serde_json::json!({"id":"empty","function":{"name":"noop"}}),
        &mut stream.pending,
    );
    assert!(stream.pending.is_empty());
    stream.tool_call_accumulators.apply(
        &serde_json::json!({"id":"empty","function":{"name":"noop","arguments":""}}),
        &mut stream.pending,
    );
    assert!(stream.pending.is_empty());
    stream.flush_tool_call_accumulators();
    stream.flush_tool_call_accumulators();
    assert!(
        matches!(stream.pending.pop_front(), Some(StreamEvent::ToolUseStart { id, name }) if id == "empty" && name == "noop")
    );
    assert!(
        matches!(stream.pending.pop_front(), Some(StreamEvent::ToolUseEndFor { id }) if id == "empty")
    );
    assert!(stream.pending.is_empty());
}

#[test]
fn positional_fallback_tool_call_ids_are_unique_across_responses() {
    fn parse_id() -> String {
        let mut stream = test_stream();
        stream.tool_call_accumulators.apply(
            &serde_json::json!({"id":"bash:0","function":{"name":"bash","arguments":r#"{"command":"echo ok"}"#}}),
            &mut stream.pending,
        );
        stream.flush_tool_call_accumulators();

        match stream.pending.pop_front() {
            Some(StreamEvent::ToolUseStart { id, name }) => {
                assert_eq!(name, "bash");
                assert!(id.starts_with("toolu_"), "unexpected fallback id: {id}");
                id
            }
            event => panic!("expected tool-use start, got {event:?}"),
        }
    }

    let first_turn_id = parse_id();
    let second_turn_id = parse_id();

    assert_ne!(first_turn_id, second_turn_id);
}

#[test]
fn failed_choice_discards_open_tools_and_does_not_emit_success() {
    for choice in [
        serde_json::json!({"finish_reason":"error","delta":{"error":{"message":"failed"}}}),
        serde_json::json!({"finish_reason":"error"}),
        serde_json::json!({"delta":{"error":{"message":"failed"}}}),
    ] {
        let start = serde_json::json!({"choices":[{"delta":{"tool_calls":[{
            "index":0,"id":"a","function":{"name":"read","arguments":"{}"}
        }]}}]});
        let failure = serde_json::json!({"choices":[choice]});
        let mut stream = test_stream();
        stream.buffer = format!("data: {start}\n\ndata: {failure}\n\ndata: [DONE]\n\n");
        let events = futures::executor::block_on(stream.collect::<Vec<_>>());
        assert!(
            matches!(events.as_slice(), [
            Ok(StreamEvent::ToolUseStart { .. }),
            Ok(StreamEvent::ToolInputDeltaFor { .. }),
            Ok(StreamEvent::Error { message, .. })
        ] if message == "failed" || message == "OpenRouter error"),
            "{events:?}"
        );
    }
}
