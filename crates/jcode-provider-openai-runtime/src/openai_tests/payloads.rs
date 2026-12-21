// Purpose: Compare HTTP request settings, WebSocket field selection and continuation output accounting.
// Invariants: Remove only previously observed output. A nonempty terminal output supersedes streamed items.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── external: serde_json [test]
// └── external: std [test]

#[test]
fn test_build_response_request_includes_stream_for_http() {
    let request = OpenAIProvider::build_response_request(
        "gpt-5.4",
        "system".to_string(),
        &[],
        &[],
        false,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        None,
        None,
        None,
        None,
    );
    assert_eq!(request["stream"], serde_json::json!(true));
    assert_eq!(request["store"], serde_json::json!(false));
}

#[test]
fn test_websocket_payload_strips_stream_and_background() {
    let mut request = OpenAIProvider::build_response_request(
        "gpt-5.4",
        "system".to_string(),
        &[serde_json::json!({"role": "user", "content": "hello"})],
        &[],
        false,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        None,
        None,
        None,
        None,
    );

    assert_eq!(request["stream"], serde_json::json!(true));

    request["background"] = serde_json::json!(true);

    let obj = request.as_object_mut().expect("request is object");
    obj.insert(
        "type".to_string(),
        serde_json::Value::String("response.create".to_string()),
    );
    obj.remove("stream");
    obj.remove("background");

    assert!(
        request.get("stream").is_none(),
        "stream must be stripped for WebSocket payloads"
    );
    assert!(
        request.get("background").is_none(),
        "background must be stripped for WebSocket payloads"
    );
    assert_eq!(request["type"], serde_json::json!("response.create"));
}

#[test]
fn test_websocket_payload_preserves_required_fields() {
    let mut request = OpenAIProvider::build_response_request(
        "gpt-5.4",
        "system prompt".to_string(),
        &[serde_json::json!({"role": "user", "content": "hello"})],
        &[serde_json::json!({"type": "function", "name": "bash"})],
        false,
        Some(16384),
        Some("high"),
        None,
        None,
        None,
        None,
    );

    let obj = request.as_object_mut().expect("request is object");
    obj.insert(
        "type".to_string(),
        serde_json::Value::String("response.create".to_string()),
    );
    obj.remove("stream");
    obj.remove("background");

    assert_eq!(request["type"], "response.create");
    assert_eq!(request["model"], "gpt-5.4");
    assert_eq!(request["instructions"], "system prompt");
    assert!(request["input"].is_array());
    assert!(request["tools"].is_array());
    assert_eq!(request["max_output_tokens"], serde_json::json!(16384));
    assert_eq!(
        request["reasoning"],
        serde_json::json!({"effort": "high", "summary": "auto"})
    );
    assert_eq!(request["tool_choice"], "auto");
}

#[test]
fn test_websocket_continuation_request_excludes_transport_fields() {
    let base_request = OpenAIProvider::build_response_request(
        "gpt-5.4",
        "system".to_string(),
        &[],
        &[serde_json::json!({"type": "function", "name": "bash"})],
        false,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        Some("flex"),
        Some("jcode-test-cache"),
        Some("24h"),
        Some(160_000),
    );

    let mut continuation = serde_json::json!({
        "type": "response.create",
        "previous_response_id": "resp_abc123",
        "input": [{"role": "user", "content": "follow up"}],
    });

    if let Some(model) = base_request.get("model") {
        continuation["model"] = model.clone();
    }
    if let Some(tools) = base_request.get("tools") {
        continuation["tools"] = tools.clone();
    }
    if let Some(instructions) = base_request.get("instructions") {
        continuation["instructions"] = instructions.clone();
    }
    if let Some(context_management) = base_request.get("context_management") {
        continuation["context_management"] = context_management.clone();
    }
    if let Some(service_tier) = base_request.get("service_tier") {
        continuation["service_tier"] = service_tier.clone();
    }
    if let Some(prompt_cache_key) = base_request.get("prompt_cache_key") {
        continuation["prompt_cache_key"] = prompt_cache_key.clone();
    }
    if let Some(prompt_cache_retention) = base_request.get("prompt_cache_retention") {
        continuation["prompt_cache_retention"] = prompt_cache_retention.clone();
    }
    continuation["store"] = serde_json::json!(false);
    continuation["parallel_tool_calls"] = serde_json::json!(false);

    assert!(
        continuation.get("stream").is_none(),
        "continuation request must not include stream"
    );
    assert!(
        continuation.get("background").is_none(),
        "continuation request must not include background"
    );
    assert_eq!(continuation["type"], "response.create");
    assert_eq!(continuation["previous_response_id"], "resp_abc123");
    assert_eq!(continuation["model"], "gpt-5.4");
    assert_eq!(continuation["service_tier"], "flex");
    assert_eq!(continuation["prompt_cache_key"], "jcode-test-cache");
    assert_eq!(continuation["prompt_cache_retention"], "24h");
    assert_eq!(
        continuation["context_management"],
        serde_json::json!([
            {
                "type": "compaction",
                "compact_threshold": 160_000,
            }
        ])
    );
}

#[test]
fn test_websocket_continuation_delta_skips_reasoning_items() {
    let input = vec![
        serde_json::json!({
            "type": "message",
            "role": "user",
            "content": [{ "type": "input_text", "text": "first" }]
        }),
        serde_json::json!({
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": "ok" }]
        }),
        serde_json::json!({
            "type": "reasoning",
            "id": "rs_duplicate_from_previous_response",
            "summary": []
        }),
        serde_json::json!({
            "type": "function_call_output",
            "call_id": "call_1",
            "output": "done"
        }),
        serde_json::json!({
            "type": "message",
            "role": "user",
            "content": [{ "type": "input_text", "text": "continue" }]
        }),
    ];

    let (delta, skipped_reasoning) = persistent_ws_incremental_items(&input, 2, &[]);

    assert_eq!(skipped_reasoning, 1);
    assert_eq!(delta.len(), 2);
    assert!(
        delta
            .iter()
            .all(|item| item.get("type").and_then(|value| value.as_str()) != Some("reasoning")),
        "previous_response_id deltas must not replay rs_* reasoning items"
    );
    assert_eq!(delta[0]["type"], "function_call_output");
    assert_eq!(delta[1]["type"], "message");
}

#[test]
fn websocket_delta_removes_only_matched_previous_response_output() {
    let output = vec![
        serde_json::json!({"type":"message", "id":"msg_1", "status":"completed", "role":"assistant", "phase":"commentary", "content":[{"type":"output_text", "text":"Working", "annotations":[]}]}),
        serde_json::json!({"type":"function_call", "id":"fc_1", "status":"completed", "call_id":"call_1", "name":"read", "arguments":"{ \"path\": \"file\" }"}),
    ];
    let replay_text = serde_json::json!({"type":"message", "role":"assistant", "content":[{"type":"output_text", "text":"Working"}]});
    let replay_call = serde_json::json!({"type":"function_call", "call_id":"call_1", "name":"read", "arguments":"{\"path\":\"file\"}"});
    let callback =
        serde_json::json!({"type":"function_call_output", "call_id":"call_1", "output":"done"});
    let injected = serde_json::json!({"type":"message", "role":"assistant", "content":[{"type":"output_text", "text":"Client-injected history"}]});
    let injected_call = serde_json::json!({"type":"function_call", "call_id":"client_call", "name":"read", "arguments":"{}"});
    let user = serde_json::json!({"type":"message", "role":"user", "content":[{"type":"input_text", "text":"next"}]});
    let input = vec![
        user.clone(),
        replay_text.clone(),
        replay_call,
        callback.clone(),
        injected.clone(),
        injected_call.clone(),
        replay_text.clone(),
        user.clone(),
    ];
    let (delta, skipped) = persistent_ws_incremental_items(&input, 1, &output);
    assert_eq!(skipped, 2);
    assert_eq!(
        delta,
        vec![callback, injected, injected_call, replay_text, user]
    );
    assert_eq!(input.len(), 8, "full canonical history must not be mutated");
    let (without_output, skipped) = persistent_ws_incremental_items(&input, 1, &[]);
    assert_eq!(without_output, input[1..]);
    assert_eq!(skipped, 0);
}

#[test]
fn websocket_delta_matches_visible_citations_without_rewriting_provider_output() {
    let marker = "\u{e200}cite\u{e202}turn0view0\u{e201}";
    let annotation = serde_json::json!({"type":"url_citation", "start_index":6,
        "end_index":6+marker.chars().count(), "url":"https://example.org", "title":"Source"});
    for (annotations, visible) in [
        (vec![annotation], "Read. [Source](<https://example.org>)"),
        (vec![], "Read."),
    ] {
        let raw = serde_json::json!({"type":"message","role":"assistant", "content":[{"type":"output_text", "text":format!("Read. {marker}"), "annotations":annotations}]});
        let mut output = vec![];
        observe_ws_response_output_event(
            &serde_json::json!({"type":"response.output_item.done", "item":raw}),
            &mut output,
        );
        let replay = serde_json::json!({"type":"message", "role":"assistant", "content":[{"type":"output_text", "text":visible}]});
        let (delta, skipped) =
            persistent_ws_incremental_items(&[replay.clone(), replay.clone()], 0, &output);
        assert_eq!(skipped, 1);
        assert_eq!(delta, vec![replay]);
        assert_eq!(output, vec![raw]);
    }
}

#[test]
fn websocket_delta_preserves_unmatched_nontext_assistant_content() {
    let previous = serde_json::json!({"type":"message", "role":"assistant", "content":[{"type":"refusal", "refusal":"previous"}]});
    let injected = serde_json::json!({"type":"message", "role":"assistant", "content":[{"type":"refusal", "refusal":"different"}]});
    let (delta, skipped) =
        persistent_ws_incremental_items(std::slice::from_ref(&injected), 0, &[previous]);
    assert_eq!(delta, vec![injected]);
    assert_eq!(skipped, 0);
}

#[test]
fn websocket_delta_does_not_replay_custom_tool_calls_as_functions() {
    for input in [
        serde_json::json!("{ \"action\": \"spawn\" }"),
        serde_json::json!({"action":"spawn"}),
    ] {
        let output = serde_json::json!({
            "type":"custom_tool_call", "id":"ctc_1", "status":"completed",
            "call_id":"call_1", "name":"swarm", "input":input,
        });
        let replay = serde_json::json!({
            "type":"function_call", "call_id":"call_1", "name":"swarm",
            "arguments":"{\"action\":\"spawn\"}",
        });
        let callback = serde_json::json!({
            "type":"function_call_output", "call_id":"call_1", "output":"done",
        });
        let (delta, skipped) =
            persistent_ws_incremental_items(&[replay, callback.clone()], 0, &[output]);
        assert_eq!(delta, vec![callback]);
        assert_eq!(skipped, 1);
    }
}

#[test]
fn websocket_delta_matches_normalized_empty_tool_arguments() {
    for arguments in ["", " ", "null", " null "] {
        let output = serde_json::json!({
            "type":"function_call", "call_id":"call_1", "name":"read",
            "arguments":arguments,
        });
        let replay = serde_json::json!({
            "type":"function_call", "call_id":"call_1", "name":"read",
            "arguments":"{}",
        });
        let (delta, skipped) = persistent_ws_incremental_items(&[replay], 0, &[output]);
        assert!(delta.is_empty());
        assert_eq!(skipped, 1);
    }
}

#[test]
fn websocket_delta_preserves_modified_custom_tool_calls() {
    let output = serde_json::json!({
        "type":"custom_tool_call", "call_id":"call_1", "name":"read",
        "input":"{\"path\":\"old\"}",
    });
    for (id, name, arguments) in [
        ("call_2", "read", "{\"path\":\"old\"}"),
        ("call_1", "write", "{\"path\":\"old\"}"),
        ("call_1", "read", "{\"path\":\"new\"}"),
    ] {
        let replay = serde_json::json!({
            "type":"function_call", "call_id":id, "name":name, "arguments":arguments,
        });
        let (delta, skipped) = persistent_ws_incremental_items(
            std::slice::from_ref(&replay),
            0,
            std::slice::from_ref(&output),
        );
        assert_eq!(delta, vec![replay]);
        assert_eq!(skipped, 0);
    }
}

#[test]
fn websocket_output_bookkeeping_uses_completed_output_without_duplicates() {
    let item = serde_json::json!({"type":"function_call", "call_id":"call_1", "name":"read", "arguments":"{}"});
    let mut output = Vec::new();
    observe_ws_response_output(
        &serde_json::json!({"type":"response.output_item.done", "item":item}).to_string(),
        &mut output,
    );
    assert_eq!(output, vec![item.clone()]);
    observe_ws_response_output(
        r#"{"type":"response.completed","response":{}}"#,
        &mut output,
    );
    assert_eq!(output, vec![item.clone()]);
    observe_ws_response_output(
        &serde_json::json!({"type":"response.completed", "response":{"output":[item.clone()]}})
            .to_string(),
        &mut output,
    );
    assert_eq!(output, vec![item.clone()]);
    observe_ws_response_output(
        r#"{"type":"response.completed","response":{"output":[]}}"#,
        &mut output,
    );
    assert_eq!(output, vec![item]);
}

#[test]
fn websocket_empty_terminal_output_preserves_calls_for_next_delta() {
    let call = serde_json::json!({
        "type":"function_call", "id":"fc_1", "status":"completed",
        "call_id":"call_1", "name":"swarm", "arguments":"{\"action\":\"spawn\"}",
    });
    let mut output = Vec::new();
    observe_ws_response_output(
        &serde_json::json!({"type":"response.output_item.done", "item":call.clone()}).to_string(),
        &mut output,
    );
    observe_ws_response_output(
        r#"{"type":"response.completed","response":{"output":[]}}"#,
        &mut output,
    );
    let callback = serde_json::json!({
        "type":"function_call_output", "call_id":"call_1", "output":"spawned",
    });
    let (delta, skipped) = persistent_ws_incremental_items(&[call, callback.clone()], 0, &output);
    assert_eq!(
        delta,
        vec![callback],
        "only the tool result is new to the provider"
    );
    assert_eq!(skipped, 1);
}

#[test]
fn websocket_nonempty_terminal_output_remains_authoritative() {
    let mut output = vec![serde_json::json!({"type":"message", "id":"old"})];
    let final_item = serde_json::json!({"type":"message", "id":"final"});
    observe_ws_response_output(
        &serde_json::json!({"type":"response.completed", "response":{"output":[final_item.clone()]}}).to_string(),
        &mut output,
    );
    assert_eq!(output, vec![final_item]);
    output.clear();
    observe_ws_response_output(
        r#"{"type":"response.completed","response":{"output":[]}}"#,
        &mut output,
    );
    assert!(
        output.is_empty(),
        "no output must not fabricate a prior response"
    );
}
