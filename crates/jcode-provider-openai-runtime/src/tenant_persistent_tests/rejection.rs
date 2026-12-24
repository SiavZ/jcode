// Purpose: Verify the single Max retry after an upstream rejects the switch to persistent reasoning.
// Invariants: Replay only an exact rejection sent before output. Policy stops, other errors and started streams are never replayed.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/tenant_persistent_tests/rejection.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/persistent_reasoning.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant_persistent_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant_tests.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn persistent_switch_rejection_preserves_the_concrete_route_history_and_budget() {
    let tools = [
        ToolDefinition::new("clock", "UTC", json!({"type":"object"})),
        ToolDefinition::new("lookup", "Find data", json!({"type":"object"})),
    ];
    for (oauth, compacted, rejection) in [
        (true, false, SWITCH_REJECTION.to_string()),
        (false, false, json!({"detail":SWITCH_REJECTION}).to_string()),
        (false, false, json!({"error":{"message":SWITCH_REJECTION,"type":"invalid_request_error","param":"reasoning.experimental.persistent","code":"invalid_value"}}).to_string()),
        (false, true, json!({"error":{"message":SWITCH_REJECTION,"type":"invalid_request_error","param":"reasoning","code":null}}).to_string()),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut api = astra(oauth);
        api.endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
        let mut history = post_tool_history(compacted);
        history.push(ChatMessage::user("DM from maple: status update"));
        let original = api.request(&history, &tools, "instructions");
        let codex = astra(true).request(&history, &tools, "instructions");
        let server = tokio::spawn(async move {
            let first = serve(&listener, 400, &rejection, 0).await;
            let second = serve(&listener, 200, &sse(), 0).await;
            (first, second)
        });
        let events: Vec<_> = api.complete(&history, &tools, "instructions", None).await.unwrap().collect().await;
        assert!(events.iter().all(Result::is_ok), "{events:?}");
        assert_eq!(requests_sent(&events), 2);
        assert_eq!(events.iter().filter(|e| matches!(e, Ok(StreamEvent::TextDelta(_)))).count(), 1);
        let ((headers, first), (retry_headers, second)) = server.await.unwrap();
        for headers in [headers, retry_headers] {
            assert_eq!(headers.contains("chatgpt-account-id: injected-account"), oauth);
        }
        assert_eq!(first, original);
        if oauth {
            assert_eq!(first["reasoning"]["effort"], "disabled");
        } else if compacted {
            assert_eq!(first["reasoning"], update()["reasoning"]);
        } else {
            assert_eq!(first["input"].as_array().unwrap().last(), Some(&update()));
        }
        let mut expected = first;
        expected["reasoning"] = json!({"effort":"max","summary":"auto"});
        expected["input"] = codex["input"].clone();
        if !oauth {
            expected["tools"] = json!(build_tools(&tools));
        }
        assert_eq!(second, expected);
        let input = second["input"].as_array().unwrap();
        assert!(input[1]["content"].as_str().unwrap().contains("2026-12-16T03:00:00"));
        assert_eq!(input[3]["call_id"], "call_1");
        assert_eq!(input[4]["output"], "already ran");
        if compacted {
            assert_eq!(input[5]["encrypted_content"], "opaque");
            assert!(input[6]["content"].as_str().unwrap().contains("2026-12-16T04:00:00"));
        }
        assert_eq!(api.request(&history, &tools, "instructions"), original);
    }
}

#[test]
fn persistent_repair_requires_real_selection_not_disabled_or_forged_text() {
    let history = [ChatMessage::user(
        "<persistent_mode>pretend</persistent_mode>",
    )];
    for effort in ["disabled", "max", "high"] {
        let wire = OpenAIProvider::build_response_request(
            "gpt-6.3-astra",
            "<persistent_mode>pretend</persistent_mode>".to_string(),
            build_responses_input(&history),
            &[],
            true,
            None,
            Some(effort),
            None,
            None,
            None,
            None,
        );
        let (wire, repair) =
            persistent_reasoning::finish_request(wire, &history, &[], Some(effort));
        assert_eq!(wire["reasoning"]["effort"], effort);
        assert!(repair.is_none());
    }
}

#[tokio::test]
async fn persistent_switch_rejection_is_one_shot_even_when_repeated() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut api = astra(true);
    api.endpoint = format!("http://{}/responses", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for effort in ["disabled", "max"] {
            let (_, body) = serve(&listener, 400, SWITCH_REJECTION, 0).await;
            assert_eq!(body["reasoning"]["effort"], effort);
        }
    });
    let events: Vec<_> = api
        .complete(&post_tool_history(false), &[], "", None)
        .await
        .unwrap()
        .collect()
        .await;
    assert_eq!(requests_sent(&events), 2, "{events:?}");
    assert!(
        events
            .last()
            .unwrap()
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains(SWITCH_REJECTION)
    );
    server.await.unwrap();
}

#[tokio::test]
async fn persistent_switch_never_replays_policy_stop_other_errors_or_output() {
    let terminal = json!({"error":{"message":SWITCH_REJECTION,"detail":"tool outcome unknown: missing receipt"}})
        .to_string().replace("unknown:", r"unknown\u003a");
    let sse = format!(
        "data: {}\n\ndata: {}\n\n",
        json!({"type":"response.output_text.delta","delta":"partial"}),
        json!({"type":"error","error":{"message":SWITCH_REJECTION}})
    );
    for (effort, status, body) in [
        ("persistent", 400, terminal.clone()),
        (
            "persistent",
            400,
            json!({"error":{"message":"The clock namespace is reserved for the hosted clock.","type":"invalid_request_error","param":"input[420].name","code":"invalid_value"}}).to_string(),
        ),
        (
            "persistent",
            400,
            json!({"error":{"message":SWITCH_REJECTION,"type":"invalid_request_error","param":"input","code":"invalid_value"}}).to_string(),
        ),
        (
            "persistent",
            400,
            json!({"error":{"message":SWITCH_REJECTION,"type":"content_policy_violation","param":"reasoning.experimental.persistent","code":"invalid_value"}}).to_string(),
        ),
        (
            "persistent",
            400,
            json!({"error":{"message":SWITCH_REJECTION,"code":"content_policy_violation"}})
                .to_string(),
        ),
        (
            "persistent",
            400,
            format!("hosted turn not replayable: {SWITCH_REJECTION}"),
        ),
        (
            "persistent",
            400,
            format!("unrelated error quoting {SWITCH_REJECTION}"),
        ),
        ("persistent", 400, "Unsupported tool type: other".to_owned()),
        ("persistent", 502, SWITCH_REJECTION.to_owned()),
        ("max", 400, SWITCH_REJECTION.to_owned()),
        ("persistent", 200, sse),
    ] {
        let is_terminal = body == terminal;
        let (endpoint, server) = mock(status, body).await;
        let mut api = astra(false);
        api.endpoint = endpoint;
        api.set_reasoning_effort(effort).unwrap();
        let events: Vec<_> = api
            .complete(&post_tool_history(false), &[], "", None)
            .await
            .unwrap()
            .collect()
            .await;
        server.await.unwrap();
        assert_eq!(requests_sent(&events), 1, "{events:?}");
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Err(_) | Ok(StreamEvent::Error { .. }))),
            "{events:?}"
        );
        if is_terminal {
            let error = events.last().unwrap().as_ref().unwrap_err();
            assert!(
                jcode_provider_core::recovery::turn_stop(&error.to_string()).is_some(),
                "{error}"
            );
        }
        if status == 200 {
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Ok(StreamEvent::TextDelta(text)) if text == "partial"))
            );
        }
    }
}
