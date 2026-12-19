// Purpose: Exercise route selection, request history, tool calls and incremental Responses events.
// Invariants: Arbitrary byte splits preserve text and call arguments and invalid usage windows stay absent.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/opencode_go_responses/tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_request.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_responses.rs
// ├── external: anyhow [test]
// ├── external: bytes [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use crate::opencode_go_request::{build_request, model_uses_responses_api};
use jcode_message_types::{Message, ToolDefinition};
#[test]
fn resolved_model_metadata_dedupes_and_resets_per_attempt() {
    for _attempt in 0..2 {
        let mut stream = super::ResponsesStream::new(futures::stream::empty());
        for data in [
            r#"{"type":"response.created","model":"requested-alias","response":{}}"#,
            r#"{"type":"response.created","response":{"model":" "}}"#,
            r#"{"type":"response.created","response":{"model":"actual-snapshot"}}"#,
            r#"{"type":"response.in_progress","response":{"model":"actual-snapshot"}}"#,
            r#"{"type":"response.in_progress","response":{"model":"other-snapshot"}}"#,
        ] {
            stream.parse_event(data);
        }
        let models = stream
            .pending
            .iter()
            .filter_map(|event| match event {
                super::StreamEvent::ResolvedModel { model } => Some(model.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(models, ["actual-snapshot", "other-snapshot"]);
    }
}

use super::*;
use futures::StreamExt;

#[test]
fn queued_payload_is_moved_without_reallocating_and_preserves_order() {
    let mut stream = ResponsesStream::new(futures::stream::empty());
    let text = "large queued tool input".repeat(65536);
    let pointer = text.as_ptr();
    let capacity = text.capacity();
    stream.pending.push(StreamEvent::ToolInputDelta(text));
    stream.pending.push(StreamEvent::ToolUseEnd);
    match stream.next_event().expect("queued payload") {
        StreamEvent::ToolInputDelta(text) => {
            assert_eq!(text.as_ptr(), pointer);
            assert_eq!(text.capacity(), capacity);
            assert_eq!(text, "large queued tool input".repeat(65536));
        }
        event => panic!("unexpected event: {event:?}"),
    }
    assert!(matches!(stream.next_event(), Some(StreamEvent::ToolUseEnd)));
    assert!(stream.next_event().is_none());
}

#[test]
fn only_open_code_go_responses_models_use_responses() {
    assert!(model_uses_responses_api(
        "https://opencode.ai/zen/go/v1",
        Some("opencode-go"),
        "gpt-5.6-luna"
    ));
    assert!(!model_uses_responses_api(
        "https://opencode.ai/zen/go/v1",
        Some("opencode-go"),
        "kimi-k2.7-code"
    ));
    for model in ["grok-4.7", "gpt-6-luna"] {
        assert!(model_uses_responses_api(
            "https://opencode.ai/zen/go/v1",
            Some("opencode-go"),
            model
        ));
    }
    assert!(!model_uses_responses_api(
        "https://opencode.ai/zen/v1",
        Some("opencode"),
        "gpt-5.6-luna"
    ));
}

#[test]
fn native_muse_responses_route_is_scoped_to_its_official_endpoint() {
    assert!(model_uses_responses_api(
        "https://api.meta.ai/v1",
        Some("muse-subscription"),
        "muse-wonder-1.0"
    ));
    assert!(!model_uses_responses_api(
        "https://api.meta.ai/v1",
        Some("meta-muse"),
        "muse-wonder-1.0"
    ));
    assert!(!model_uses_responses_api(
        "https://example.com/v1",
        Some("muse-subscription"),
        "muse-wonder-1.0"
    ));
}

#[test]
fn subscription_usage_requires_valid_measured_windows() {
    let value = serde_json::json!({"usage": {
        "window": {"used_percent": 42.5, "window_duration_mins": 300, "resets_at": 1792320000u64},
        "weekly": {"used_percent": 12}
    }});
    let detail = subscription_usage_detail(&value).unwrap();
    assert!(detail.contains("300min 42.5% used"));
    assert!(detail.contains("weekly 12.0% used"));
    assert!(detail.contains("1792320000"));
    for invalid in [
        serde_json::json!({}),
        serde_json::json!({"window": {"used_percent": -1}}),
        serde_json::json!({"window": {"used_percent": 101}}),
        serde_json::json!({"window": {"used_percent": "secret"}}),
    ] {
        assert!(subscription_usage_detail(&invalid).is_none());
    }
}

#[test]
fn subscription_usage_stream_event_reaches_status_display() {
    let mut stream = ResponsesStream::new(futures::stream::empty());
    stream.parse_event(
        r#"{"type":"response.subscription_usage","usage":{"window":{"used_percent":0}}}"#,
    );
    assert!(
        matches!(stream.next_event(), Some(StreamEvent::StatusDetail { detail }) if detail.contains("0.0% used"))
    );
    stream.parse_event(r#"{"type":"response.subscription_usage","usage":{}}"#);
    assert!(stream.next_event().is_none());
}

#[test]
fn request_uses_responses_input_and_instructions() {
    let request = build_request(
        &[Message::user("hello")],
        &[],
        "system",
        "gpt-5.6-luna",
        Some("high"),
        Some(128),
        Value::clone,
    );
    assert_eq!(request["model"], "gpt-5.6-luna");
    assert_eq!(request["instructions"], "system");
    assert_eq!(request["input"][0]["content"][0]["type"], "input_text");
    assert_eq!(request["reasoning"]["effort"], "high");
    assert_eq!(request["max_output_tokens"], 128);
}

#[test]
fn native_muse_request_retains_history_system_and_jcode_tools() {
    let messages = [
        Message::user("Earlier context: project is in /work/project"),
        Message::assistant_text("I will use that workspace"),
        Message::user("Now inspect its files"),
    ];
    let tool = ToolDefinition::new(
        "read",
        "Read a file using Jcode workspace policy",
        serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}}),
    );
    let request = build_request(
        &messages,
        &[tool],
        "Use only Jcode-approved tools in /work/project",
        "muse-wonder-1.0",
        Some("high"),
        None,
        Value::clone,
    );
    assert_eq!(request["input"].as_array().unwrap().len(), 3);
    assert_eq!(
        request["input"][0]["content"][0]["text"],
        "Earlier context: project is in /work/project"
    );
    assert_eq!(
        request["input"][2]["content"][0]["text"],
        "Now inspect its files"
    );
    assert_eq!(request["tools"][0]["name"], "read");
    assert_eq!(
        request["instructions"],
        "Use only Jcode-approved tools in /work/project"
    );
    assert_eq!(request["model"], "muse-wonder-1.0");
}

#[test]
fn responses_stream_preserves_unicode_at_every_byte_split() {
    let text = "café 中文 🦀 e\u{301}";
    let arguments = serde_json::json!({"query": text}).to_string();
    let events = [
        serde_json::json!({"type": "response.output_text.delta", "delta": text}),
        serde_json::json!({"type": "response.output_item.added", "item": {
            "type": "function_call", "id": "item_1", "call_id": "call_1", "name": "search"
        }}),
        serde_json::json!({"type": "response.function_call_arguments.delta", "item_id": "item_1", "delta": arguments}),
        serde_json::json!({"type": "response.function_call_arguments.done", "item_id": "item_1"}),
        serde_json::json!({"type": "response.completed", "response": {}}),
    ];
    for newline in ["\n", "\r\n"] {
        let payload = events
            .iter()
            .map(|event| format!("data: {event}{newline}{newline}"))
            .collect::<String>()
            .into_bytes();
        // Include empty chunks at either end, every two-chunk split, and
        // one-byte chunks that split all multibyte characters repeatedly.
        let chunkings = (0..=payload.len())
            .map(|split| {
                vec![
                    Bytes::copy_from_slice(&payload[..split]),
                    Bytes::copy_from_slice(&payload[split..]),
                ]
            })
            .chain(std::iter::once(
                payload
                    .iter()
                    .map(|byte| Bytes::copy_from_slice(&[*byte]))
                    .collect(),
            ));
        for (split, chunks) in chunkings.enumerate() {
            let actual = futures::executor::block_on(
                ResponsesStream::new(futures::stream::iter(chunks.into_iter().map(Ok)))
                    .collect::<Vec<_>>(),
            )
            .into_iter()
            .collect::<anyhow::Result<Vec<_>>>()
            .expect("response events");
            assert_eq!(actual.len(), 5, "newline {newline:?}, split {split}");
            assert!(
                matches!(&actual[0], StreamEvent::TextDelta(value) if value == text),
                "newline {newline:?}, split {split}: {:?}",
                actual[0]
            );
            assert!(
                matches!(&actual[1], StreamEvent::ToolUseStart { id, name } if id == "call_1" && name == "search")
            );
            assert!(
                matches!(&actual[2], StreamEvent::ToolInputDelta(value) if value == &arguments),
                "newline {newline:?}, split {split}: {:?}",
                actual[2]
            );
            assert!(matches!(actual[3], StreamEvent::ToolUseEnd));
            assert!(matches!(actual[4], StreamEvent::MessageEnd { .. }));
        }
    }
}

#[test]
fn responses_stream_handles_crlf_reasoning_text_and_usage() {
    let payload = concat!(
        "event: response.reasoning.delta\r\n",
        "data: {\"type\":\"response.reasoning.delta\",\"delta\":\"plan\"}\r\n",
        "\r\n",
        "event: response.output_text.delta\r\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"done\"}\r\n",
        "\r\n",
        "event: response.completed\r\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":3,\"output_tokens\":2}}}\r\n",
        "\r\n",
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let events = runtime.block_on(async {
        let mut stream =
            ResponsesStream::new(futures::stream::iter(vec![Ok(Bytes::from(payload))]));
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            events.push(event.expect("response event"));
        }
        events
    });
    assert!(matches!(events[0], StreamEvent::ThinkingStart));
    assert!(matches!(events[1], StreamEvent::ThinkingDelta(ref text) if text == "plan"));
    assert!(matches!(events[2], StreamEvent::ThinkingEnd));
    assert!(matches!(events[3], StreamEvent::TextDelta(ref text) if text == "done"));
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::TokenUsage {
            input_tokens: Some(3),
            output_tokens: Some(2),
            ..
        }
    )));
    assert!(matches!(
        events.last(),
        Some(StreamEvent::MessageEnd { .. })
    ));
}
