// Purpose: Feed terminal, reasoning, tool-call, compaction and image events through the shared parser.
// Invariants: Preserve stop reasons and avoid duplicate tool arguments and reasoning summaries after live deltas.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/parsing_tools.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/stream.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]

#[test]
fn test_parse_openai_response_completed_captures_incomplete_stop_reason() {
    let data = r#"{"type":"response.completed","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}}"#;
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();

    let event = parse_openai_response_event(
        data,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected message end");
    match event {
        StreamEvent::MessageEnd { stop_reason } => {
            assert_eq!(stop_reason.as_deref(), Some("max_output_tokens"));
        }
        other => panic!("expected MessageEnd, got {:?}", other),
    }
}

#[test]
fn test_parse_openai_response_completed_without_stop_reason() {
    let data = r#"{"type":"response.completed","response":{"status":"completed"}}"#;
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();

    let event = parse_openai_response_event(
        data,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected message end");
    match event {
        StreamEvent::MessageEnd { stop_reason } => {
            assert!(stop_reason.is_none());
        }
        other => panic!("expected MessageEnd, got {:?}", other),
    }
}

#[test]
fn test_parse_openai_response_completed_commentary_phase_sets_stop_reason() {
    let data = r#"{"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"Still working"}]}]}}"#;
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();

    let event = parse_openai_response_event(
        data,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected message end");
    match event {
        StreamEvent::MessageEnd { stop_reason } => {
            assert_eq!(stop_reason.as_deref(), Some("commentary"));
        }
        other => panic!("expected MessageEnd, got {:?}", other),
    }
}

#[test]
fn test_parse_openai_response_incomplete_emits_message_end_with_reason() {
    let data = r#"{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"content_filter"}}}"#;
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();

    let event = parse_openai_response_event(
        data,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected message end");
    match event {
        StreamEvent::MessageEnd { stop_reason } => {
            assert_eq!(stop_reason.as_deref(), Some("content_filter"));
        }
        other => panic!("expected MessageEnd, got {:?}", other),
    }
}

#[test]
fn test_parse_openai_response_function_call_arguments_streaming() {
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();

    let added = r#"{"type":"response.output_item.added","item":{"id":"fc_123","type":"function_call","call_id":"call_123","name":"batch","arguments":""}}"#;
    let first = parse_openai_response_event(
        added,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("tool name must be emitted at output_item.added");
    assert!(matches!(first, StreamEvent::ToolUseStart { id, name }
        if id == "call_123" && name == "batch"));
    assert!(pending.is_empty());

    let delta = r#"{"type":"response.function_call_arguments.delta","item_id":"fc_123","delta":"{\"tool_calls\":[{\"tool\":\"read\"}]"}"#;
    let event = parse_openai_response_event(
        delta,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("argument fragments must stream before completion");
    assert!(
        matches!(event, StreamEvent::ToolInputDeltaFor { ref id, ref delta }
        if id == "call_123" && delta == r#"{"tool_calls":[{"tool":"read"}]"#)
    );
    assert!(pending.is_empty());

    let done = r#"{"type":"response.function_call_arguments.done","item_id":"fc_123","arguments":"{\"tool_calls\":[{\"tool\":\"read\"}]}"}"#;
    let event = parse_openai_response_event(
        done,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("only the unstreamed suffix should be emitted");
    assert!(
        matches!(event, StreamEvent::ToolInputDeltaFor { ref id, ref delta } if id == "call_123" && delta == "}")
    );
    assert!(
        matches!(pending.pop_front(), Some(StreamEvent::ToolUseEndFor { id }) if id == "call_123")
    );
    assert!(pending.is_empty());
    assert!(streaming_tool_calls.is_empty());
    assert!(completed_tool_items.contains("fc_123"));
}

#[test]
fn test_parse_openai_response_output_item_done_skips_duplicate_after_arguments_done() {
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::from(["fc_123".to_string()]);
    let mut pending = VecDeque::new();

    let duplicate_done = r#"{"type":"response.output_item.done","item":{"id":"fc_123","type":"function_call","call_id":"call_123","name":"batch","arguments":"{\"tool_calls\":[]}"}}"#;
    let event = parse_openai_response_event(
        duplicate_done,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    );

    assert!(event.is_none(), "duplicate function call should be skipped");
    assert!(pending.is_empty());
    assert!(completed_tool_items.contains("fc_123"));
}

#[test]
fn test_parse_openai_response_output_item_done_emits_native_compaction() {
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();

    let compaction_done = r#"{"type":"response.output_item.done","item":{"id":"cmp_123","type":"compaction","encrypted_content":"enc_abc"}}"#;
    let event = parse_openai_response_event(
        compaction_done,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected compaction event");

    match event {
        StreamEvent::Compaction {
            trigger,
            pre_tokens,
            openai_encrypted_content,
        } => {
            assert_eq!(trigger, "openai_native_auto");
            assert_eq!(pre_tokens, None);
            assert_eq!(openai_encrypted_content.as_deref(), Some("enc_abc"));
        }
        other => panic!("expected Compaction, got {:?}", other),
    }
    assert!(pending.is_empty());
}

#[test]
fn test_parse_openai_response_output_item_done_emits_reasoning_item() {
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();

    let reasoning_done = r#"{
        "type":"response.output_item.done",
        "item":{
            "id":"rs_123",
            "type":"reasoning",
            "status":"completed",
            "encrypted_content":"enc_reasoning",
            "summary":[{"type":"summary_text","text":"Checked the constraints."}]
        }
    }"#;
    let event = parse_openai_response_event(
        reasoning_done,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected reasoning event");

    match event {
        StreamEvent::OpenAIReasoning {
            id,
            summary,
            encrypted_content,
            status,
        } => {
            assert_eq!(id, "rs_123");
            assert_eq!(summary, vec!["Checked the constraints.".to_string()]);
            assert_eq!(encrypted_content.as_deref(), Some("enc_reasoning"));
            assert_eq!(status.as_deref(), Some("completed"));
        }
        other => panic!("expected OpenAIReasoning, got {:?}", other),
    }
    assert!(matches!(
        pending.pop_front(),
        Some(StreamEvent::ThinkingStart)
    ));
    assert!(
        matches!(pending.pop_front(), Some(StreamEvent::ThinkingDelta(text)) if text == "Checked the constraints.")
    );
    assert!(matches!(
        pending.pop_front(),
        Some(StreamEvent::ThinkingEnd)
    ));
}

#[test]
fn test_reasoning_item_done_does_not_replay_summary_after_live_deltas() {
    // Regression: OpenAI streams the reasoning summary live via
    // `response.reasoning_summary_text.delta`, then repeats the full summary
    // inside the `response.output_item.done` reasoning item. Replaying it
    // rendered the thinking text twice in the TUI.
    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();

    let delta =
        r#"{"type":"response.reasoning_summary_text.delta","delta":"Checked the constraints."}"#;
    let event = parse_openai_response_event(
        delta,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected thinking delta");
    assert!(
        matches!(event, StreamEvent::ThinkingDelta(text) if text == "Checked the constraints.")
    );

    let reasoning_done = r#"{
        "type":"response.output_item.done",
        "item":{
            "id":"rs_123",
            "type":"reasoning",
            "status":"completed",
            "encrypted_content":"enc_reasoning",
            "summary":[{"type":"summary_text","text":"Checked the constraints."}]
        }
    }"#;
    let event = parse_openai_response_event(
        reasoning_done,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected reasoning item event");
    assert!(
        matches!(event, StreamEvent::OpenAIReasoning { .. }),
        "expected OpenAIReasoning (for history persistence), got {:?}",
        event
    );
    assert!(
        pending.is_empty(),
        "summary must not be replayed as thinking events after live deltas: {:?}",
        pending
    );
}

#[test]
fn test_parse_openai_response_image_generation_saves_metadata_and_emits_event() {
    let _lock = jcode_base::storage::lock_test_env();
    let original_dir = std::env::current_dir().expect("current dir");
    let temp = tempfile::Builder::new()
        .prefix("jcode-openai-image-test-")
        .tempdir()
        .expect("tempdir");
    std::env::set_current_dir(temp.path()).expect("set temp cwd");

    let mut response_text = Default::default();
    let mut saw_thinking_delta = false;
    let mut streaming_tool_calls = HashMap::new();
    let mut completed_tool_items = HashSet::new();
    let mut pending = VecDeque::new();
    let data = r#"{
        "type":"response.output_item.done",
        "item":{
            "id":"ig_test_123",
            "type":"image_generation_call",
            "status":"completed",
            "output_format":"png",
            "revised_prompt":"A polished robot painter prompt",
            "result":"AQID"
        }
    }"#;

    let event = parse_openai_response_event(
        data,
        &mut response_text,
        &mut saw_thinking_delta,
        &mut streaming_tool_calls,
        &mut completed_tool_items,
        &mut pending,
    )
    .expect("expected generated image event");

    let (image_path, metadata_path) = match event {
        StreamEvent::GeneratedImage {
            id,
            path,
            metadata_path,
            output_format,
            revised_prompt,
        } => {
            assert_eq!(id, "ig_test_123");
            assert_eq!(output_format, "png");
            assert_eq!(
                revised_prompt.as_deref(),
                Some("A polished robot painter prompt")
            );
            (path, metadata_path.expect("metadata path"))
        }
        other => panic!("expected GeneratedImage, got {:?}", other),
    };

    assert!(std::path::Path::new(&image_path).exists());
    assert!(std::path::Path::new(&metadata_path).exists());
    match pending.pop_front() {
        Some(StreamEvent::TextDelta(markdown)) => {
            assert!(markdown.contains("![Generated image]"));
            assert!(markdown.contains("Metadata saved"));
        }
        other => panic!(
            "expected generated image markdown TextDelta, got {:?}",
            other
        ),
    }

    let metadata: Value = serde_json::from_slice(
        &std::fs::read(&metadata_path).expect("read generated image metadata"),
    )
    .expect("metadata json");
    assert_eq!(metadata["schema_version"], serde_json::json!(1));
    assert_eq!(metadata["provider"], serde_json::json!("openai"));
    assert_eq!(
        metadata["native_tool"],
        serde_json::json!("image_generation")
    );
    assert_eq!(
        metadata["revised_prompt"],
        serde_json::json!("A polished robot painter prompt")
    );
    assert!(metadata["response_item"].get("result").is_none());

    std::env::set_current_dir(original_dir).expect("restore cwd");
}
