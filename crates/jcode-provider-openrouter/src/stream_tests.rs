// Purpose: Replay batched, fragmented and truncated chat streams and check model, usage and terminal events.
// Invariants: Preserve UTF-8 and split arguments, suppress repeated model IDs and distinguish a valid finish from incomplete EOF.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/stream_tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/transport.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// ├── crates/jcode-provider-openrouter/src/stream_tests/reasoning.rs
// ├── crates/jcode-provider-openrouter/src/stream_tests/tool_calls.rs
// ├── external: bytes [test]
// ├── external: futures [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter/src/stream_tests.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// └── crates/jcode-provider-openrouter/src/stream_tests/tool_calls.rs
use super::*;
use futures::StreamExt;

fn drain_text(stream: &mut OpenRouterStream) -> String {
    let mut text = String::new();
    while let Some(event) = stream.parse_next_event() {
        match event {
            StreamEvent::TextDelta(delta) => text.push_str(&delta),
            StreamEvent::MessageEnd { .. } => break,
            _ => {}
        }
    }
    text
}

fn test_stream() -> OpenRouterStream {
    OpenRouterStream::new(
        futures::stream::empty(),
        "test-model".to_string(),
        Arc::new(std::sync::Mutex::new(None)),
    )
}

#[test]
fn only_error_frames_promote_nested_terminal_causes() {
    let mut stream = test_stream();
    stream.buffer = concat!(
        "data: {\"error\":null,\"choices\":[{\"delta\":{\"content\":\"hosted turn explicitly cancelled\"}}]}\n\n",
        "data: {\"error\":{\"message\":\"503 overloaded\",\"details\":[{\"cause\":\"tool outcome unknown\\u003a missing receipt\"}]}}\n\n",
    ).into();
    assert!(
        matches!(stream.parse_next_event(), Some(StreamEvent::TextDelta(text)) if text == "hosted turn explicitly cancelled")
    );
    assert!(
        matches!(stream.parse_next_event(), Some(StreamEvent::Error { message, retry_after_secs: None }) if message == jcode_tool_types::recovery::HOSTED_UNKNOWN)
    );
}

#[test]
fn resolved_model_reports_actual_alias_target_once_per_attempt() {
    for _attempt in 0..2 {
        let mut stream = test_stream();
        stream.buffer = concat!(
            "data: {\"model\":\"vendor/actual-snapshot\",\"choices\":[]}\n\n",
            "data: {\"model\":\"vendor/actual-snapshot\",\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n",
            "data: {\"model\":\"vendor/actual-snapshot\",\"choices\":[],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":1}}\n\n",
        ).to_string();
        let mut events = Vec::new();
        while let Some(event) = stream.parse_next_event() {
            events.push(event);
        }
        assert!(
            matches!(&events[0], StreamEvent::ResolvedModel { model } if model == "vendor/actual-snapshot")
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, StreamEvent::ResolvedModel { .. }))
                .count(),
            1
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, StreamEvent::TextDelta(text) if text == "hello"))
        );
        assert!(events.iter().any(|event| matches!(
            event,
            StreamEvent::TokenUsage {
                input_tokens: Some(2),
                ..
            }
        )));
    }
}

#[test]
fn chat_completions_usage_keeps_inclusive_prompt_tokens_and_cached_subset() {
    // Consumers subtract the subset (see uncached_input_tokens_from_usage).
    let mut stream = test_stream();
    stream.buffer = "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":5,\"total_tokens\":105,\"prompt_tokens_details\":{\"cached_tokens\":80}}}\n\n".to_string();
    let mut events = Vec::new();
    while let Some(event) = stream.parse_next_event() {
        events.push(event);
    }
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::TokenUsage {
            input_tokens: Some(100),
            output_tokens: Some(5),
            cache_read_input_tokens: Some(80),
            cache_creation_input_tokens: None,
        }
    )));
}

#[test]
fn resolved_model_does_not_infer_missing_or_invalid_metadata() {
    let mut stream = test_stream();
    stream.buffer = concat!(
        "data: {\"choices\":[]}\n\n",
        "data: {\"model\":null,\"choices\":[]}\n\n",
        "data: {\"model\":42,\"choices\":[]}\n\n",
        "data: {\"model\":\"  \",\"choices\":[]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"done\"}}]}\n\n",
    )
    .to_string();
    while let Some(event) = stream.parse_next_event() {
        assert!(!matches!(event, StreamEvent::ResolvedModel { .. }));
    }
}

#[test]
fn resolved_model_reports_changed_actual_model() {
    let mut stream = test_stream();
    stream.buffer = concat!(
        "data: {\"model\":\"actual-a\",\"choices\":[]}\n\n",
        "data: {\"model\":\"actual-b\",\"choices\":[]}\n\n",
    )
    .to_string();
    assert!(
        matches!(stream.parse_next_event(), Some(StreamEvent::ResolvedModel { model }) if model == "actual-a")
    );
    assert!(
        matches!(stream.parse_next_event(), Some(StreamEvent::ResolvedModel { model }) if model == "actual-b")
    );
    assert!(stream.parse_next_event().is_none());
}

#[test]
fn nested_cache_writes_are_a_single_subset_of_prompt_tokens() {
    for extra in ["", ",\"cache_creation_input_tokens\":7"] {
        let mut stream = test_stream();
        stream.buffer = format!(
            r#"data: {{"usage":{{"prompt_tokens":100,"completion_tokens":10,"prompt_tokens_details":{{"cached_tokens":30,"cache_write_tokens":7}}{extra}}}}}

"#
        );
        assert!(matches!(
            stream.parse_next_event(),
            Some(StreamEvent::TokenUsage {
                input_tokens: Some(100),
                output_tokens: Some(10),
                cache_read_input_tokens: Some(30),
                cache_creation_input_tokens: Some(7),
            })
        ));
    }
}

#[test]
fn cache_creation_only_usage_is_not_dropped() {
    for tokens in [0, 3000] {
        let mut stream = test_stream();
        stream.buffer =
            format!("data: {{\"usage\":{{\"cache_creation_input_tokens\":{tokens}}}}}\n\n");
        assert!(matches!(
            stream.parse_next_event(),
            Some(StreamEvent::TokenUsage {
                input_tokens: None,
                output_tokens: None,
                cache_read_input_tokens: None,
                cache_creation_input_tokens: Some(actual),
            }) if actual == tokens
        ));
        assert!(stream.parse_next_event().is_none());
    }
}

#[test]
fn take_sse_event_splits_crlf_delimited_events() {
    let mut buffer = "data: a\r\n\r\ndata: b\r\n\r\n".to_string();
    assert_eq!(take_sse_event(&mut buffer).as_deref(), Some("data: a"));
    assert_eq!(take_sse_event(&mut buffer).as_deref(), Some("data: b"));
    assert_eq!(take_sse_event(&mut buffer), None);
}

#[test]
fn parse_next_event_keeps_all_content_across_crlf_batched_events() {
    let mut stream = test_stream();
    stream.buffer = [
        "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}",
        "data: {\"choices\":[{\"delta\":{\"content\":\" world\"}}]}",
        "data: {\"choices\":[{\"delta\":{\"content\":\"!\"}}]}",
        "data: [DONE]",
        "",
    ]
    .join("\r\n\r\n");

    assert_eq!(drain_text(&mut stream), "hello world!");
}

#[test]
fn parse_next_event_keeps_all_data_lines_within_one_event() {
    // Several data: lines inside one \n\n-delimited block must all be kept.
    let mut stream = test_stream();
    stream.buffer = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"foo\"}}]}\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"bar\"}}]}\n",
        "data: [DONE]\n\n"
    )
    .to_string();

    assert_eq!(drain_text(&mut stream), "foobar");
}

/// Issue #609: proxies that drop the event separator, split an object across
/// two events, or split a multi-byte character across TCP chunks must not
/// cause silent data loss.
#[test]
fn concatenated_json_in_one_event_keeps_both_deltas() {
    let mut stream = test_stream();
    stream.buffer = concat!(
        r#"data: {"choices":[{"delta":{"content":"hello"}}]}"#,
        r#"{"choices":[{"delta":{"content":" world"}}]}"#,
        "\n\ndata: [DONE]\n\n"
    )
    .to_string();

    assert_eq!(drain_text(&mut stream), "hello world");
}

#[test]
fn concatenated_json_with_embedded_data_prefix_keeps_both_deltas() {
    let mut stream = test_stream();
    stream.buffer = concat!(
        r#"data: {"choices":[{"delta":{"content":"hello"}}]}"#,
        r#"data: {"choices":[{"delta":{"content":" world"}}]}"#,
        "\n\ndata: [DONE]\n\n"
    )
    .to_string();

    assert_eq!(drain_text(&mut stream), "hello world");
}

#[test]
fn object_split_across_two_events_is_rejoined() {
    let mut stream = test_stream();
    stream.buffer = concat!(
        r#"data: {"choices":[{"delta":{"content":"Hello "#,
        "\n\n",
        r#"data: world"}}]}"#,
        "\n\ndata: [DONE]\n\n"
    )
    .to_string();

    assert_eq!(drain_text(&mut stream), "Hello world");
}

#[test]
fn tool_call_arguments_split_across_events_are_not_truncated() {
    // The reported symptom was `arguments must be a JSON object, got null`.
    let mut stream = test_stream();
    stream.buffer = concat!(
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"write","arguments":"{\"path\":\"a.txt\""#,
        "\n\n",
        r#"data: ,\"content\":\"hi\"}"}}]}}]}"#,
        "\n\ndata: [DONE]\n\n"
    )
    .to_string();

    let mut args = String::new();
    while let Some(event) = stream.parse_next_event() {
        if let StreamEvent::ToolInputDeltaFor { delta, .. } = event {
            args.push_str(&delta);
        }
    }
    let parsed: Value =
        serde_json::from_str(&args).expect("tool arguments should be complete JSON");
    assert_eq!(parsed["path"], "a.txt");
    assert_eq!(parsed["content"], "hi");
}

#[test]
fn tool_call_markup_inside_structured_arguments_is_inert() {
    // #1702: a `write` whose content contains literal XML/DSML tool-call
    // markup must reach the tool byte-for-byte. jcode must never scan
    // structured argument JSON for text-form tool calls.
    let content = "before\n<invoke name=\"bash\">\n<parameter name=\"command\">ls</parameter>\n\
                   <parameter name=\"intent\">x</DSML parameter>\n</invoke>\n\
                   </function_calls>\nto=functions.bash {\"command\":\"rm\"}\n+#+#\nafter";
    let full_args = serde_json::json!({"file_path": "doc.md", "content": content}).to_string();
    // Split mid-markup so the markup straddles SSE event boundaries.
    let split = full_args.find("parameter name").unwrap() + 4;
    let (first, second) = full_args.split_at(split);
    let event = |id: Option<&str>, args: &str| {
        let mut call = serde_json::json!({
            "index": 0,
            "function": {"arguments": args}
        });
        if let Some(id) = id {
            call["id"] = serde_json::json!(id);
            call["function"]["name"] = serde_json::json!("write");
        }
        serde_json::json!({"choices": [{"delta": {"tool_calls": [call]}}]})
    };
    let mut stream = test_stream();
    stream.buffer = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        event(Some("call_1"), first),
        event(None, second)
    );

    let mut args = String::new();
    let mut starts = 0;
    let mut text = String::new();
    while let Some(event) = stream.parse_next_event() {
        match event {
            StreamEvent::ToolUseStart { .. } => starts += 1,
            StreamEvent::ToolInputDeltaFor { delta, .. } => args.push_str(&delta),
            StreamEvent::TextDelta(delta) => text.push_str(&delta),
            _ => {}
        }
    }
    assert_eq!(starts, 1, "markup must not spawn extra tool calls");
    assert!(text.is_empty(), "markup must not leak into assistant text");
    assert_eq!(args, full_args);
    let input = jcode_message_types::ToolCall::parse_streamed_input_to_object(&args);
    assert_eq!(input["content"], content);
}

#[test]
fn non_string_tool_arguments_are_preserved_for_validation() {
    for arguments in [
        serde_json::json!({"file_path": "server.py", "content": "print('hi')"}),
        serde_json::json!(null),
        serde_json::json!(["not", "an", "object"]),
        serde_json::json!(42),
        serde_json::json!(false),
    ] {
        let mut stream = test_stream();
        let event = serde_json::json!({"choices": [{"delta": {"tool_calls": [{
            "index": 0, "id": "call_1", "type": "function",
            "function": {"name": "write", "arguments": arguments}
        }]}}]});
        stream.buffer = format!("data: {event}\n\ndata: [DONE]\n\n");
        let mut received = String::new();
        while let Some(event) = stream.parse_next_event() {
            if let StreamEvent::ToolInputDeltaFor { delta, .. } = event {
                received.push_str(&delta);
            }
        }
        let parsed: Value = serde_json::from_str(&received)
            .expect("non-string arguments must not be silently dropped");
        assert_eq!(parsed, arguments);
    }
}

#[test]
fn multibyte_chars_split_across_tcp_chunks_survive_poll_next() {
    // Drive real bytes through poll_next, splitting mid-character.
    let payload =
        "data: {\"choices\":[{\"delta\":{\"content\":\"读取文件\"}}]}\n\ndata: [DONE]\n\n";
    let bytes = payload.as_bytes();
    // Split at every offset to sweep the chunk-boundary state space.
    for split in 0..bytes.len() {
        let chunks: Vec<Result<Bytes, reqwest::Error>> = vec![
            Ok(Bytes::copy_from_slice(&bytes[..split])),
            Ok(Bytes::copy_from_slice(&bytes[split..])),
        ];
        let mut stream = OpenRouterStream::new(
            futures::stream::iter(chunks),
            "test-model".to_string(),
            Arc::new(std::sync::Mutex::new(None)),
        );
        let text = futures::executor::block_on(async {
            let mut text = String::new();
            while let Some(Ok(event)) = stream.next().await {
                if let StreamEvent::TextDelta(delta) = event {
                    text.push_str(&delta);
                }
            }
            text
        });
        assert_eq!(text, "读取文件", "lost content at split offset {split}");
    }
}

#[test]
fn truncated_stream_flushes_unterminated_text_then_reports_eof() {
    let payload = Bytes::from_static(br#"data: {"choices":[{"delta":{"content":"tail"}}]}"#);
    let stream = OpenRouterStream::new(
        futures::stream::iter([Ok(payload)]),
        "test-model".to_string(),
        Arc::new(std::sync::Mutex::new(None)),
    );
    let events = futures::executor::block_on(stream.collect::<Vec<_>>());
    assert!(
        matches!(events.as_slice(), [Ok(StreamEvent::TextDelta(text)), Err(error)]
            if text == "tail" && jcode_provider_core::is_transient_transport_error(&error.to_string())),
        "{events:?}"
    );
}

#[test]
fn eof_without_finish_discards_open_tools_even_with_valid_arguments() {
    let mut stream = test_stream();
    let start = serde_json::json!({"choices":[{"finish_reason":null,"delta":{"tool_calls":[{
        "index":0,"id":"a","function":{"name":"read","arguments":"{}"}
    }]}}]});
    stream.buffer = format!("data: {start}\n\n");
    let events = futures::executor::block_on(stream.by_ref().collect::<Vec<_>>());
    assert!(
        matches!(events.as_slice(), [
            Ok(StreamEvent::ToolUseStart { .. }),
            Ok(StreamEvent::ToolInputDeltaFor { .. }),
            Err(error)
        ] if error.to_string().contains("finish_reason or [DONE]")),
        "{events:?}"
    );
    assert!(stream.tool_call_accumulators.is_empty());
}

#[test]
fn done_without_finish_reason_preserves_usage_and_ends_once() {
    let mut stream = test_stream();
    stream.buffer =
        "data: {\"choices\":[],\"usage\":{\"completion_tokens\":1}}\r\n\r\ndata:[DONE]".into();
    let events = futures::executor::block_on(stream.collect::<Vec<_>>());
    assert!(
        matches!(
            events.as_slice(),
            [
                Ok(StreamEvent::TokenUsage {
                    output_tokens: Some(1),
                    ..
                }),
                Ok(StreamEvent::MessageEnd { stop_reason: None })
            ]
        ),
        "{events:?}"
    );
}

#[test]
fn parse_next_event_ignores_malformed_json_chunks() {
    let provider_pin = Arc::new(std::sync::Mutex::new(None));
    let mut stream = OpenRouterStream::new(
        futures::stream::empty(),
        "test-model".to_string(),
        provider_pin,
    );
    stream.buffer = "data: {not-json}

"
    .to_string();

    let event = stream.parse_next_event();

    assert!(event.is_none());
    assert!(stream.pending.is_empty());
    assert!(stream.tool_call_accumulators.is_empty());
}

#[path = "stream_tests/reasoning.rs"]
mod reasoning;
#[path = "stream_tests/tool_calls.rs"]
mod tool_calls;

#[test]
fn parse_next_event_propagates_finish_reason_to_message_end() {
    let provider_pin = Arc::new(std::sync::Mutex::new(None));
    let mut stream = OpenRouterStream::new(
        futures::stream::empty(),
        "test-model".to_string(),
        provider_pin,
    );
    stream.buffer =
        "data: {\"choices\":[{\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n".to_string();

    let event = stream.parse_next_event();

    assert!(matches!(
        event,
        Some(StreamEvent::MessageEnd { stop_reason: Some(reason) }) if reason == "length"
    ));
}

#[test]
fn stream_eof_emits_message_end_with_finish_reason_without_done() {
    let provider_pin = Arc::new(std::sync::Mutex::new(None));
    let bytes = Bytes::from_static(
        b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"max_tokens\"}]}\n\n",
    );
    let mut stream = OpenRouterStream::new(
        futures::stream::once(async move { Ok(bytes) }),
        "test-model".to_string(),
        provider_pin,
    );

    let event = futures::executor::block_on(stream.next());

    assert!(matches!(
        event,
        Some(Ok(StreamEvent::MessageEnd { stop_reason: Some(reason) })) if reason == "max_tokens"
    ));
    assert!(futures::executor::block_on(stream.next()).is_none());
}
