// Purpose: Verify client deadlines for persistent reasoning across API failover, direct repair, notifications and compacted history.
// Invariants: A budget never drops tool results or compaction state. A timestamp overflow cannot partially mutate the input.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/persistent_budget_payloads.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/responses_input.rs
// ├── crates/jcode-provider-openai-runtime/src/persistent_reasoning.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
#[test]
fn persistent_compacted_api_failover_keeps_tool_results_and_client_deadline() {
    let _guard = jcode_base::storage::lock_test_env();
    let model = "gpt-6.3-astra";
    let provider = OpenAIProvider::new(api_key_creds("sk-test-compacted"));
    provider.set_model(model).unwrap();
    provider.set_reasoning_effort("persistent").unwrap();
    let mut prompt = user_text("keep going");
    prompt.timestamp = Some("2026-12-15T01:00:00Z".parse().unwrap());
    let mut history = vec![
        ChatMessage {
            role: Role::User,
            content: vec![ContentBlock::OpenAICompaction {
                encrypted_content: "opaque".into(),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        assistant_tool_use("call_1", "read", serde_json::json!({})),
        ChatMessage::tool_result("call_1", "already ran", false),
        user_text("retry interrupted execution"),
        prompt,
    ];
    let request = |history: &[ChatMessage]| {
        provider.response_request_for_model(model, history, &[], "instructions", false)
    };
    let first = request(&history);
    assert_eq!(first["reasoning"]["effort"], "max");
    assert!(!persistent_reasoning::enabled(&first));
    assert_eq!(first["tools"], serde_json::json!([]));
    let input = first["input"].as_array().unwrap();
    assert_eq!(input[1]["encrypted_content"], "opaque");
    assert_eq!(function_call_outputs(input, "call_1"), ["already ran"]);
    assert!(
        !input
            .iter()
            .any(|item| item["type"] == "configuration_update")
    );
    assert!(
        input[input.len() - 2]["content"]
            .as_str()
            .unwrap()
            .contains("2026-12-16T01:00:00")
    );
    history.push(assistant_tool_use("call_2", "read", serde_json::json!({})));
    history.push(ChatMessage::tool_result("call_2", "done", false));
    let next = request(&history);
    assert!(next["input"].as_array().unwrap().starts_with(input));
    assert_eq!(provider.reasoning_effort().as_deref(), Some("persistent"));
    provider.set_reasoning_effort("max").unwrap();
    let explicit_max = request(&history);
    assert_eq!(
        &explicit_max["input"].as_array().unwrap()[1..],
        build_responses_input(&history)
    );
}

#[test]
fn persistent_direct_repair_preserves_the_original_prompt_budget_and_wire_settings() {
    let _guard = jcode_base::storage::lock_test_env();
    let model = "gpt-6.3-astra";
    let provider = OpenAIProvider::new(api_key_creds("sk-test-repair"));
    provider.set_model(model).unwrap();
    provider.set_reasoning_effort("persistent").unwrap();
    let mut prompt = user_text("read this");
    prompt.timestamp = Some("2026-12-15T01:00:00Z".parse().unwrap());
    let history = [
        prompt,
        assistant_tool_use(
            "call_time",
            "clock",
            serde_json::json!({"action":"curr_time"}),
        ),
        ChatMessage::tool_result("call_time", "2026-12-15T01:00:01Z", false),
        assistant_tool_use("call_1", "read", serde_json::json!({})),
        ChatMessage::tool_result("call_1", "already ran", false),
    ];
    let (mut wire, repair) =
        provider.prepare_response_request(model, &history, &[], "instructions", false);
    assert!(persistent_reasoning::enabled(&wire));
    assert_eq!(wire["input"][2]["name"], "jcode_local_clock");
    assert_eq!(wire["input"][3]["call_id"], "call_time");
    let mut expected = wire.clone();
    expected["input"] =
        provider.response_request_for_model(model, &history, &[], "instructions", true)["input"]
            .take();
    expected["reasoning"] = serde_json::json!({"effort":"max","summary":"auto"});
    repair.unwrap().apply(&mut wire);
    assert_eq!(wire, expected);
    assert_eq!(provider.reasoning_effort().as_deref(), Some("persistent"));
}

#[test]
fn persistent_client_budget_keeps_the_wire_prefix_across_notifications() {
    let _guard = jcode_base::storage::lock_test_env();
    let model = "gpt-6.3-astra";
    let provider = OpenAIProvider::new(api_key_creds("sk-test-notifications"));
    provider.set_model(model).unwrap();
    provider.set_reasoning_effort("persistent").unwrap();
    // The original user prompt is inside the compacted context. The first
    // visible round is a tool call and a reminder, not a new user turn.
    let mut history = vec![
        ChatMessage {
            role: Role::User,
            content: vec![ContentBlock::OpenAICompaction {
                encrypted_content: "opaque".into(),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        assistant_tool_use("old", "read", serde_json::json!({})),
        ChatMessage::tool_result("old", "done", false),
        ChatMessage::user(jcode_base::todo::SWARM_PARALLELISM_NUDGE_MESSAGE),
    ];
    for oauth in [false, true] {
        let input = |history: &[ChatMessage]| {
            let stamped = ChatMessage::with_timestamps(history);
            let mut request =
                provider.response_request_for_model(model, &stamped, &[], "sys", oauth);
            assert_eq!(
                request["reasoning"]["effort"],
                if oauth { "disabled" } else { "max" }
            );
            std::mem::take(request["input"].as_array_mut().unwrap())
        };
        history.truncate(4);
        let first = input(&history);
        assert_eq!(
            first,
            input(&history),
            "a retry must not read the wall clock"
        );
        assert_eq!(first.len(), 6);
        assert!(first[2]["content"].as_str().unwrap().contains("24 hours"));
        assert_eq!(first[3]["type"], "function_call");
        assert_eq!(first[4]["type"], "function_call_output");
        let mut result = ChatMessage::tool_result("shot", "captured", false);
        result.content.push(ContentBlock::Image {
            media_type: "image/png".into(),
            data: "YXNk".into(),
        });
        history.extend([
            assistant_tool_use("shot", "read", serde_json::json!({})),
            result,
            ChatMessage::user("DM from maple: ready"),
            ChatMessage::user("Cross-swarm DM from maple (swarm 'test'): ready"),
            ChatMessage::user("broadcast from maple: ready"),
            ChatMessage::user("#builds from maple: ready"),
            ChatMessage::user("<system-reminder>check progress</system-reminder>"),
            ChatMessage::user("[System reminder: your previous response ended before completion]"),
        ]);
        let next = input(&history);
        assert!(next.starts_with(&first));
        assert_eq!(
            next.len(),
            first.len() + 9,
            "tool media and context must not renew a deadline"
        );
        history.push(user_text("legacy prompt with no timestamp"));
        let legacy = input(&history);
        assert!(legacy.starts_with(&next));
        assert_eq!(legacy.len(), next.len() + 2);
        assert_eq!(legacy, input(&history));
    }
}

#[test]
fn persistent_client_budget_does_not_shift_onto_discarded_compaction() {
    use jcode_base::provider::openai_request::OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS;

    let mut discarded = user_text("summary");
    discarded.content.push(ContentBlock::OpenAICompaction {
        encrypted_content: "x".repeat(OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS + 1),
    });
    let mut prompt = ChatMessage::user("# Notes from today: review the diff");
    prompt.timestamp = Some("2026-12-15T03:00:00Z".parse().unwrap());
    let messages = [discarded, prompt];
    let prefix = build_responses_input(&messages[..1]);
    assert_eq!(prefix.len(), 2);
    let mut input = build_responses_input(&messages);
    persistent_reasoning::insert_client_budgets(&mut input, &messages);
    assert!(input.starts_with(&prefix));
    assert_eq!(input.len(), 4);
    assert!(
        input[2]["content"]
            .as_str()
            .unwrap()
            .contains("2026-12-16T03:00:00")
    );
    assert_eq!(input[3]["role"], "user");
}

#[test]
fn persistent_astra_requests_replace_effort_with_clock_and_deadline() {
    let _guard = jcode_base::storage::lock_test_env();
    let model = "gpt-6.3-astra";
    let provider = OpenAIProvider::new(CodexCredentials {
        access_token: "persistent-astra-payload-fixture".into(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    });
    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec![model.into(), "gpt-6-astra".into()],
    );
    provider.set_model(model).unwrap();
    // Clear any local test-runner override to simulate a fresh configuration.
    provider.set_reasoning_effort("").unwrap();
    assert_eq!(provider.reasoning_effort().as_deref(), Some("persistent"));
    for oauth in [false, true] {
        let req = provider.response_request_for_model(model, &[], &[], "", oauth);
        if oauth {
            assert_eq!(req["reasoning"]["effort"], "disabled");
            assert!(req["reasoning"].get("experimental").is_none());
            assert!(
                req["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|t| t["type"] != "clock")
            );
            let mut user = ChatMessage::user("start");
            user.timestamp = Some("2026-01-01T00:00:00Z".parse().unwrap());
            let call = assistant_tool_use("call_time", "clock", serde_json::json!({}));
            let result = ChatMessage::tool_result("call_time", "noon", false);
            let req =
                provider.response_request_for_model(model, &[user, call, result], &[], "", oauth);
            assert!(
                req["input"][0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("2026-01-02T00:00:00")
            );
            continue;
        }
        for mode in [
            OpenAITransportMode::Auto,
            OpenAITransportMode::WebSocket,
            OpenAITransportMode::HTTPS,
        ] {
            assert!(matches!(mode.for_request(&req), OpenAITransportMode::HTTPS));
            assert_eq!(
                mode.for_request(&serde_json::json!({"reasoning":{"effort":"max"}}))
                    .as_str(),
                mode.as_str()
            );
        }
        assert_eq!(
            req["reasoning"],
            serde_json::json!({"experimental":{"persistent":{"deadline":"24h"}}})
        );
        assert!(
            req["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["type"] == "clock")
        );
    }
    provider.set_reasoning_effort("low").unwrap();
    assert_eq!(provider.reasoning_effort().as_deref(), Some("low"));
    let req = provider.response_request_for_model(model, &[], &[], "", false);
    assert_eq!(req["reasoning"]["effort"], "low");
    provider.set_reasoning_effort("").unwrap();
    provider.set_model("gpt-6-astra").unwrap();
    assert_eq!(provider.reasoning_effort().as_deref(), Some("low"));
    assert_eq!(provider.effective_effort_for_model("gpt-5-pro"), None);
    assert!(provider.set_reasoning_effort("persistent").is_err());
}

// An overflowing prompt timestamp must not panic. The budget falls back to the
// relative deadline instead of a wall-clock or out-of-range date.
#[test]
fn persistent_budget_survives_an_overflowing_user_timestamp() {
    let mut message = ChatMessage::user("task");
    message.timestamp = Some(chrono::DateTime::<chrono::Utc>::MAX_UTC);
    let messages = [message];
    let mut input = build_responses_input(&messages);
    persistent_reasoning::insert_client_budgets(&mut input, &messages);
    assert_eq!(input.len(), 2);
    assert!(
        input[0]["content"]
            .as_str()
            .unwrap()
            .contains("24 hours after the start of this task")
    );
}
