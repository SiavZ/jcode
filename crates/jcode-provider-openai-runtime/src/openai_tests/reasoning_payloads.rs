// Purpose: Verify model defaults, swarm effort resolution, instruction placement and persistent reasoning budgets.
// Invariants: Preserve composed instructions and stored effort. A timestamp overflow cannot partially mutate the input.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/reasoning_payloads.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]

#[test]
fn max_and_swarm_efforts_are_preserved_at_the_strongest_api_level() {
    // Browser routes read the process-global web catalog keyed by JCODE_HOME.
    let _guard = jcode_base::storage::lock_test_env();
    let provider = OpenAIProvider::new_browser_only();
    *provider.model.try_write().unwrap() = "gpt-9.9-unobserved[web]".to_string();
    assert!(is_chatgpt_web_model(&provider.model()));
    // An unobserved web route must not invent a strongest enabled Power level.
    assert_eq!(
        provider.api_reasoning_effort_with_swarm_root(Some("swarm"), Some("max")),
        None
    );
    // This payload regression covers native API reasoning, not web availability.
    *provider.model.try_write().unwrap() = "gpt-5.4".to_string();
    // The swarm sentinel is a valid stored effort...
    assert_eq!(
        OpenAIProvider::normalize_reasoning_effort("swarm").as_deref(),
        Some("swarm")
    );
    // ...but maps to the strongest real effort when building the request.
    assert_eq!(
        provider
            .api_reasoning_effort_with_swarm_root(Some("swarm"), Some("max"))
            .as_deref(),
        Some("max")
    );
    assert_eq!(
        OpenAIProvider::normalize_reasoning_effort("max").as_deref(),
        Some("max")
    );
    assert_eq!(
        OpenAIProvider::normalize_reasoning_effort("minimal").as_deref(),
        Some("minimal")
    );
    assert_eq!(
        provider.api_reasoning_effort(Some("max")).as_deref(),
        Some("max")
    );
    assert_eq!(
        provider.api_reasoning_effort(Some("high")).as_deref(),
        Some("high")
    );
    assert_eq!(provider.api_reasoning_effort(None), None);

    let request = OpenAIProvider::build_response_request(
        "gpt-5.4",
        "system".to_string(),
        &[],
        &[],
        false,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        provider
            .api_reasoning_effort_with_swarm_root(Some("swarm"), Some("max"))
            .as_deref(),
        None,
        None,
        None,
        None,
    );
    assert_eq!(request["reasoning"]["effort"], serde_json::json!("max"));
    assert_eq!(request["reasoning"]["summary"], serde_json::json!("auto"));
}

/// GPT-5.6 Sol is jcode's default OpenAI model and defaults to `low`
/// reasoning effort when the user has not configured one. The default must
/// surface in `reasoning_effort()` (status/UI), resolve per-model (other
/// models keep their API-side default), and land in the request payload.
#[test]
fn gpt_5_6_sol_defaults_to_low_reasoning_effort() {
    assert_eq!(
        OpenAIProvider::default_reasoning_effort_for_model("gpt-5.6-sol").as_deref(),
        Some("low"),
    );
    // Long-context and cased variants resolve through canonicalization.
    assert_eq!(
        OpenAIProvider::default_reasoning_effort_for_model("GPT-5.6-Sol").as_deref(),
        Some("low"),
    );
    // Other models keep the model's own default (no forced effort).
    assert_eq!(
        OpenAIProvider::default_reasoning_effort_for_model("gpt-5.5"),
        None
    );
    assert_eq!(
        OpenAIProvider::default_reasoning_effort_for_model("gpt-5.6"),
        None,
        "the clean 5.6 release is not the Sol quality profile"
    );

    // With no stored effort, the surfaced status reflects the Sol default.
    let _guard = jcode_base::storage::lock_test_env();
    jcode_base::auth::codex::set_active_account_override(Some("sol-low-default-test".to_string()));
    let provider = OpenAIProvider::new(CodexCredentials {
        access_token: "test".to_string(),
        refresh_token: String::new(),
        id_token: None,
        account_id: None,
        expires_at: None,
    });
    jcode_base::provider::populate_account_models_for_scope(
        &provider.catalog_scope(),
        vec!["gpt-5.6-sol".to_string()],
    );
    provider.set_model("gpt-5.6-sol").unwrap();
    *provider
        .reasoning_effort
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    assert_eq!(provider.reasoning_effort().as_deref(), Some("low"));

    // An explicit user override still wins over the Sol default.
    provider.set_reasoning_effort("high").unwrap();
    assert_eq!(provider.reasoning_effort().as_deref(), Some("high"));
    jcode_base::auth::codex::set_active_account_override(None);

    // The default drives the request payload.
    let request = OpenAIProvider::build_response_request(
        "gpt-5.6-sol",
        "system".to_string(),
        &[],
        &[],
        false,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        OpenAIProvider::default_reasoning_effort_for_model("gpt-5.6-sol").as_deref(),
        None,
        None,
        None,
        None,
    );
    assert_eq!(request["reasoning"]["effort"], serde_json::json!("low"));
}

#[test]
fn response_request_places_instructions_by_model() {
    use serde_json::json;

    let system = "Base instructions\n\nProject-specific overlay";
    let history = [
        json!({"role": "user", "content": "first turn"}),
        json!({"role": "assistant", "content": "first reply"}),
        json!({"role": "user", "content": "follow-up"}),
    ];
    for (model, developer_first) in [
        ("gpt-6.3-astra", true),
        ("gpt-6.3-astra-2026-12-01", true),
        ("gpt-6.3-astral", false),
        ("gpt-6.2-astra", true),
        ("gpt-6.2-sol", true),
        ("gpt-6.1-astra", false),
        ("gpt-6.1-sol", false),
        ("gpt-5.4", false),
    ] {
        for oauth in [false, true] {
            let request = OpenAIProvider::build_response_request(
                model,
                system.into(),
                &history,
                &[],
                oauth,
                None,
                None,
                None,
                None,
                None,
                None,
            );
            let input = request["input"].as_array().unwrap();
            if developer_first {
                assert_eq!(request["instructions"], "", "{model}, oauth={oauth}");
                let (first, rest) = input.split_first().unwrap();
                assert_eq!(first["role"], "developer", "{model}, oauth={oauth}");
                let content = &first["content"];
                assert!(
                    content == system
                        || content == &json!([{"type": "input_text", "text": system}]),
                    "unexpected developer content for {model}, oauth={oauth}: {content}"
                );
                assert_eq!(rest, &history, "{model}, oauth={oauth}");
            } else {
                assert_eq!(request["instructions"], system, "{model}, oauth={oauth}");
                assert_eq!(input.as_slice(), &history, "{model}, oauth={oauth}");
            }
        }
    }
}

/// Regression guard for issue #203: prompt overlays (`AGENTS.md`,
/// `.jcode/prompt-overlay.md`) were silently dropped in ChatGPT/Codex OAuth
/// mode because the provider replaced the caller's fully-built system prompt
/// with a hardcoded ChatGPT instruction block. The composed system prompt must
/// reach the Responses API verbatim in *both* ChatGPT-OAuth and API-key modes,
/// otherwise user boot instructions are counted in prompt accounting but never
/// actually sent.
#[test]
fn test_build_response_request_passes_system_prompt_through_verbatim() {
    let system = "BASE PROMPT\n\n# Project Instructions (AGENTS.md)\nmarker-xyz";

    for is_chatgpt_mode in [true, false] {
        let request = OpenAIProvider::build_response_request(
            "gpt-5.4",
            system.to_string(),
            &[],
            &[],
            is_chatgpt_mode,
            Some(DEFAULT_MAX_OUTPUT_TOKENS),
            None,
            None,
            None,
            None,
            None,
        );
        assert_eq!(
            request["instructions"],
            serde_json::json!(system),
            "system prompt must not be rewritten (is_chatgpt_mode={is_chatgpt_mode})"
        );
    }
}

#[tokio::test]
async fn configured_swarm_root_effort_resolves_without_changing_stored_mode() {
    let _guard = jcode_base::storage::lock_test_env();
    let provider = OpenAIProvider::new_browser_only();
    *provider.model.write().await = "gpt-5.6".to_string();
    provider.model_reasoning_efforts.write().unwrap().insert(
        "gpt-5.6".to_string(),
        vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
    );
    {
        let mode = "swarm";
        provider.set_reasoning_effort(mode).unwrap();
        for (configured, expected) in [
            ("low", "low"),
            ("medium", "medium"),
            ("max", "xhigh"),
            ("none", "low"),
            ("minimal", "low"),
        ] {
            let effort =
                provider.api_reasoning_effort_with_swarm_root(Some(mode), Some(configured));
            assert_eq!(effort.as_deref(), Some(expected));
            let request = OpenAIProvider::build_response_request(
                "gpt-5.6",
                "system".into(),
                &[],
                &[],
                false,
                Some(DEFAULT_MAX_OUTPUT_TOKENS),
                effort.as_deref(),
                None,
                None,
                None,
                None,
            );
            assert_eq!(request["reasoning"]["effort"], expected);
            assert_eq!(provider.reasoning_effort().as_deref(), Some(mode));
        }
    }
    provider.model_reasoning_efforts.write().unwrap().insert(
        "gpt-5.6".to_string(),
        vec!["none".into(), "low".into(), "max".into()],
    );
    {
        let mode = "swarm";
        let effort = provider.api_reasoning_effort_with_swarm_root(Some(mode), Some("none"));
        let request = OpenAIProvider::build_response_request(
            "gpt-5.6",
            "system".into(),
            &[],
            &[],
            false,
            Some(DEFAULT_MAX_OUTPUT_TOKENS),
            effort.as_deref(),
            None,
            None,
            None,
            None,
        );
        assert_eq!(request["reasoning"]["effort"], "none");
    }
    assert_eq!(
        provider
            .api_reasoning_effort_with_swarm_root(Some("high"), Some("low"))
            .as_deref(),
        Some("high")
    );
}

#[test]
fn configured_swarm_root_effort_reads_real_config() {
    // Run this single test in a child process so changing config cannot race
    // other provider tests or reuse an already-initialized global config cache.
    if jcode_env::var_os("JCODE_TEST_SWARM_ROOT_CHILD").is_none() {
        let output = jcode_env::command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env("JCODE_TEST_SWARM_ROOT_CHILD", "1")
            .env("JCODE_SWARM_ROOT_EFFORT", "low")
            .output()
            .expect("run isolated config test");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let provider = OpenAIProvider::new_browser_only();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        *provider.model.write().await = "gpt-5.6".into();
    });
    provider.model_reasoning_efforts.write().unwrap().insert(
        "gpt-5.6".into(),
        vec!["none".into(), "low".into(), "max".into()],
    );
    {
        let (mode, expected) = ("swarm", "low");
        provider.set_reasoning_effort(mode).unwrap();
        let effort = provider.api_reasoning_effort(provider.reasoning_effort().as_deref());
        let request = OpenAIProvider::build_response_request(
            "gpt-5.6",
            "system".into(),
            &[],
            &[],
            false,
            Some(DEFAULT_MAX_OUTPUT_TOKENS),
            effort.as_deref(),
            None,
            None,
            None,
            None,
        );
        assert_eq!(request["reasoning"]["effort"], expected);
        assert_eq!(provider.reasoning_effort().as_deref(), Some(mode));
    }
}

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
