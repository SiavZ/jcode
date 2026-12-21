// Purpose: Exercise split SSE frames, thought and signature ordering, malformed tool turns, pseudo-call guards and thinking downgrade modes.
// Invariants: Check both envelope formats, flush partial input and suppress empty thought events without losing signatures.
// Outbound module/file tree:
// crates/jcode-provider-gemini/src/stream/tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-gemini/src/stream.rs
// ├── crates/jcode-provider-gemini/src/stream/sse.rs
// ├── crates/jcode-provider-gemini/src/thinking.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn sse_parser_handles_crlf_split_chunks_comments_and_done() {
    let mut parser = GeminiSseParser::new();
    let a = parser.push(": keepalive\r\ndata: {\"response\":");
    assert!(a.is_empty());
    let b =
        parser.push("{\"modelVersion\":\"gemini-4-neon\"}}\r\n\r\ndata: [DONE]\n\ndata: {\"a\":1}");
    assert_eq!(
        b,
        vec!["{\"response\":{\"modelVersion\":\"gemini-4-neon\"}}"]
    );
    let c = parser.finish();
    assert_eq!(c, vec!["{\"a\":1}"]);
}

#[test]
fn streams_thoughts_live_then_answer_text_and_signature() {
    let mut acc = GeminiStreamAccumulator::new("Antigravity", false, true);
    let mut counter = 0usize;
    let mut next_id = || {
        counter += 1;
        format!("call-{counter}")
    };

    let chunk1 = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"response":{"modelVersion":"gemini-4-neon","candidates":[{"content":{"role":"model","parts":[{"text":"Step 1 reasoning\n\n","thought":true}]}}]}}"#,
    )
    .unwrap()
    .unwrap();
    let r1 = acc.push_response(chunk1, &mut next_id);
    assert!(!r1.pseudo_tool_call_detected);
    assert!(matches!(
        r1.events.as_slice(),
        [
            StreamEvent::ResolvedModel { model },
            StreamEvent::ThinkingStart,
            StreamEvent::ThinkingDelta(t),
        ] if model == "gemini-4-neon" && t == "Step 1 reasoning\n\n"
    ));

    let chunk2 = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"response":{"modelVersion":"gemini-4-neon","candidates":[{"content":{"role":"model","parts":[{"text":"Step 2 reasoning\n\n","thought":true}]}}]}}"#,
    )
    .unwrap()
    .unwrap();
    let r2 = acc.push_response(chunk2, &mut next_id);
    assert!(matches!(
        r2.events.as_slice(),
        [StreamEvent::ThinkingDelta(t)] if t == "Step 2 reasoning\n\n"
    ));

    let chunk3 = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"response":{"candidates":[{"content":{"role":"model","parts":[{"text":"Final answer."}]}}]}}"#,
    )
    .unwrap()
    .unwrap();
    let r3 = acc.push_response(chunk3, &mut next_id);
    assert!(matches!(
        r3.events.as_slice(),
        [
            StreamEvent::ThinkingEnd,
            StreamEvent::ThinkingDone { .. },
            StreamEvent::TextDelta(t),
        ] if t == "Final answer."
    ));

    let chunk4 = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"response":{"candidates":[{"content":{"role":"model","parts":[{"text":"","thoughtSignature":"sig-xyz"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":5,"thoughtsTokenCount":42}}}"#,
    )
    .unwrap()
    .unwrap();
    let r4 = acc.push_response(chunk4, &mut next_id);
    assert!(matches!(
        r4.events.as_slice(),
        [StreamEvent::TokenUsage {
            input_tokens: Some(10),
            output_tokens: Some(47),
            ..
        }]
    ));

    match acc.finish() {
        GeminiStreamFinish::Completed { events } => {
            assert!(matches!(
                events.as_slice(),
                [
                    StreamEvent::ThinkingSignatureDelta(sig),
                    StreamEvent::MessageEnd {
                        stop_reason: Some(reason)
                    }
                ] if sig == "sig-xyz" && reason == "STOP"
            ));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[test]
fn developer_api_thought_then_signed_tool_call_streams_cleanly() {
    let mut acc = GeminiStreamAccumulator::new("Gemini", true, false);
    let mut next_id = || "gen-1".to_string();

    let c1 = decode_sse_chunk(
        GeminiSseEnvelope::DeveloperApi,
        r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"Let me check the weather.","thought":true}]}}]}"#,
    )
    .unwrap()
    .unwrap();
    let r1 = acc.push_response(c1, &mut next_id);
    assert!(matches!(
        r1.events.as_slice(),
        [StreamEvent::ThinkingStart, StreamEvent::ThinkingDelta(t)] if t == "Let me check the weather."
    ));

    let c2 = decode_sse_chunk(
        GeminiSseEnvelope::DeveloperApi,
        r#"{"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"get_weather","args":{"city":"SF"}},"thoughtSignature":"tool-sig-1"}]},"finishReason":"STOP"}]}"#,
    )
    .unwrap()
    .unwrap();
    let r2 = acc.push_response(c2, &mut next_id);
    assert!(matches!(
        r2.events.as_slice(),
        [
            StreamEvent::ThinkingEnd,
            StreamEvent::ThinkingDone { .. },
            StreamEvent::ToolUseStart { id, name },
            StreamEvent::ToolInputDelta(_),
            StreamEvent::ToolUseEnd,
            StreamEvent::ToolUseSignature(sig),
        ] if id == "gen-1" && name == "get_weather" && sig == "tool-sig-1"
    ));

    match acc.finish() {
        GeminiStreamFinish::Completed { events } => {
            assert!(matches!(
                events.as_slice(),
                [StreamEvent::MessageEnd {
                    stop_reason: Some(reason)
                }] if reason == "stop"
            ));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[test]
fn thought_only_followed_by_malformed_function_call_is_retryable_empty() {
    let mut acc = GeminiStreamAccumulator::new("Antigravity", false, true);
    let mut next_id = || "unused".to_string();

    let c1 = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"response":{"candidates":[{"content":{"role":"model","parts":[{"text":"Thinking about tool...","thought":true}]}}]}}"#,
    )
    .unwrap()
    .unwrap();
    let _ = acc.push_response(c1, &mut next_id);

    let c2 = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"response":{"candidates":[{"finishReason":"MALFORMED_FUNCTION_CALL","finishMessage":"bad call"}]}}"#,
    )
    .unwrap()
    .unwrap();
    let _ = acc.push_response(c2, &mut next_id);

    match acc.finish() {
        GeminiStreamFinish::RetryableEmpty {
            finish_reason,
            finish_message,
            events,
        } => {
            assert_eq!(finish_reason, "MALFORMED_FUNCTION_CALL");
            assert_eq!(finish_message.as_deref(), Some("bad call"));
            assert!(matches!(
                events.as_slice(),
                [StreamEvent::ThinkingEnd, StreamEvent::ThinkingDone { .. }]
            ));
        }
        other => panic!("expected RetryableEmpty, got {other:?}"),
    }
}

#[test]
fn pseudo_tool_call_guard_catches_split_chunks_without_buffering_normal_text() {
    let mut acc = GeminiStreamAccumulator::new("Antigravity", false, true);
    let mut next_id = || "unused".to_string();

    // Split `[previous tool call] read(` across 3 chunks: must NOT emit TextDelta.
    for chunk in ["[prev", "ious tool call] ", "read({\"path\":\"a\"})"] {
        let resp = VertexGenerateContentResponse {
            model_version: None,
            candidates: Some(vec![crate::GeminiCandidate {
                content: Some(crate::GeminiContent {
                    role: "model".into(),
                    parts: vec![crate::GeminiPart {
                        text: Some(chunk.into()),
                        ..Default::default()
                    }],
                }),
                finish_reason: None,
                finish_message: None,
            }]),
            prompt_feedback: None,
            usage_metadata: None,
        };
        let res = acc.push_response(resp, &mut next_id);
        assert!(res.events.is_empty(), "must not leak pseudo tool call text");
        if chunk.contains('(') {
            assert!(res.pseudo_tool_call_detected);
        } else {
            assert!(!res.pseudo_tool_call_detected);
        }
    }

    // Normal text starting with `[1]` flushes immediately on chunk #1.
    let mut normal = GeminiStreamAccumulator::new("Antigravity", false, true);
    let resp = VertexGenerateContentResponse {
        model_version: None,
        candidates: Some(vec![crate::GeminiCandidate {
            content: Some(crate::GeminiContent {
                role: "model".into(),
                parts: vec![crate::GeminiPart {
                    text: Some("[1] Hello".into()),
                    ..Default::default()
                }],
            }),
            finish_reason: None,
            finish_message: None,
        }]),
        prompt_feedback: None,
        usage_metadata: None,
    };
    let res = normal.push_response(resp, &mut next_id);
    assert!(!res.pseudo_tool_call_detected);
    assert!(matches!(
        res.events.as_slice(),
        [StreamEvent::TextDelta(t)] if t == "[1] Hello"
    ));
}

#[test]
fn decode_sse_chunk_surfaces_inline_error_frame() {
    let err = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"error":{"code":500,"message":"Internal upstream error"}}"#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("Internal upstream error"));
    let err = decode_sse_chunk(
        GeminiSseEnvelope::DeveloperApi,
        r#"{"error":{"message":"503 overloaded","details":[{"cause":"tool outcome unknown\u003a receipt missing"}]}}"#,
    )
    .unwrap_err();
    assert_eq!(
        jcode_tool_types::recovery::turn_stop(&err.to_string()),
        Some(jcode_tool_types::recovery::TurnStop::Unknown)
    );
}

#[test]
fn decode_sse_chunk_surfaces_code_assist_response_errors() {
    let err = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"response":{"error":{"message":"503 overloaded"}}}"#,
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "Gemini stream error: 503 overloaded");

    let frame = r#"{"error":null,"response":{"error":{"message":"503 overloaded","details":[{"cause":"tool outcome unknown\u003a receipt missing"}]}}}"#;
    let err = decode_sse_chunk(GeminiSseEnvelope::CodeAssist, frame).unwrap_err();
    assert_eq!(
        jcode_tool_types::recovery::turn_stop(&err.to_string()),
        Some(jcode_tool_types::recovery::TurnStop::Unknown)
    );
    assert!(decode_sse_chunk(GeminiSseEnvelope::DeveloperApi, frame).is_ok());
}

#[test]
fn decode_sse_chunk_keeps_stop_markers_in_code_assist_output_as_data() {
    let response = decode_sse_chunk(
        GeminiSseEnvelope::CodeAssist,
        r#"{"response":{"error":null,"candidates":[{"content":{"role":"model","parts":[
            {"text":"tool outcome unknown: example"},
            {"functionCall":{"name":"log","args":{"error":{"message":"tool outcome unknown: example"}}}}
        ]}}]}}"#,
    )
    .unwrap()
    .unwrap();
    let candidates = response.candidates.unwrap();
    let parts = &candidates[0].content.as_ref().unwrap().parts;
    assert_eq!(
        parts[0].text.as_deref(),
        Some("tool outcome unknown: example")
    );
    assert_eq!(
        parts[1].function_call.as_ref().unwrap().args["error"]["message"],
        "tool outcome unknown: example"
    );
}

#[test]
fn empty_thought_part_with_signature_does_not_emit_empty_thinking_delta() {
    let mut acc = GeminiStreamAccumulator::new("Gemini", false, false);
    let mut next_id = || "call_1".to_string();

    let r1 = acc.push_response(
        serde_json::from_value(serde_json::json!({
            "candidates": [{
                "content": {
                    "role": "model",
                    "parts": [
                        {"thought": true, "text": "", "thoughtSignature": "sig-only"},
                        {"text": "Final answer"}
                    ]
                },
                "finishReason": "STOP"
            }]
        }))
        .unwrap(),
        &mut next_id,
    );

    assert!(
        !r1.events.iter().any(|e| matches!(
            e,
            StreamEvent::ThinkingStart | StreamEvent::ThinkingDelta(_) | StreamEvent::ThinkingEnd
        )),
        "empty thought part must not emit ThinkingStart/ThinkingDelta: {:?}",
        r1.events
    );
    assert!(matches!(
        r1.events.as_slice(),
        [StreamEvent::TextDelta(t)] if t == "Final answer"
    ));

    let finish = acc.finish();
    let GeminiStreamFinish::Completed { events, .. } = finish else {
        panic!("expected Completed, got {finish:?}");
    };
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::ThinkingSignatureDelta(sig) if sig == "sig-only")),
        "signature from empty thought part must still be preserved: {events:?}"
    );
}

#[test]
fn thinking_request_mode_sets_dynamic_budget_or_level_and_downgrades() {
    use crate::{GeminiThinkingRequestMode, build_generation_config_for_thoughts_with_mode};

    let flash_full = build_generation_config_for_thoughts_with_mode(
        "gemini-3-flash",
        GeminiThinkingRequestMode::Full,
    )
    .unwrap()
    .thinking_config
    .unwrap();
    assert_eq!(flash_full.include_thoughts, Some(true));
    assert_eq!(flash_full.thinking_budget, Some(-1));
    assert_eq!(flash_full.thinking_level, None);

    let pro_high = build_generation_config_for_thoughts_with_mode(
        "gemini-3.1-pro-high",
        GeminiThinkingRequestMode::Full,
    )
    .unwrap()
    .thinking_config
    .unwrap();
    assert_eq!(pro_high.include_thoughts, Some(true));
    assert_eq!(pro_high.thinking_budget, None);
    assert_eq!(pro_high.thinking_level.as_deref(), Some("HIGH"));

    let claude_full = build_generation_config_for_thoughts_with_mode(
        "claude-opus-5-5-high",
        GeminiThinkingRequestMode::Full,
    )
    .unwrap()
    .thinking_config
    .unwrap();
    assert_eq!(claude_full.include_thoughts, Some(true));
    assert_eq!(claude_full.thinking_budget, None);
    assert_eq!(claude_full.thinking_level, None);

    assert_eq!(
        GeminiThinkingRequestMode::Full
            .downgrade_for_error("gemini-3-flash", "Unknown field thinkingBudget"),
        Some(GeminiThinkingRequestMode::IncludeThoughtsOnly)
    );
    assert_eq!(
        GeminiThinkingRequestMode::Full
            .downgrade_for_error("gemini-3-flash", "Unknown name thinkingConfig"),
        Some(GeminiThinkingRequestMode::Disabled)
    );
    assert_eq!(
        GeminiThinkingRequestMode::IncludeThoughtsOnly
            .downgrade_for_error("gemini-3-flash", "Unknown name thinkingConfig"),
        Some(GeminiThinkingRequestMode::Disabled)
    );
    assert_eq!(
        GeminiThinkingRequestMode::Full
            .downgrade_for_error("claude-opus-5-5-high", "Unknown field thinkingBudget"),
        Some(GeminiThinkingRequestMode::Disabled)
    );
    assert_eq!(
        GeminiThinkingRequestMode::Full
            .downgrade_for_error("gemini-3-flash", "HTTP 429 rate limited"),
        None
    );
}
