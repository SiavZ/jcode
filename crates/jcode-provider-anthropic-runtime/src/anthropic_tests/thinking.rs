// Purpose: Build adaptive and manual thinking requests and check configured swarm effort in a fresh test process.
// Invariants: Launch only the exact selected test and preserve signed thinking blocks across replay.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/thinking.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/effort.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

pub(super) fn opus_request(model: &str) -> Option<ApiThinking> {
    // Benchmark campaigns pin `claude-opus-5` at `low` effort. Opus 5 also
    // *defaults* to `low`, and an
    // explicit `low` must survive normalization, must NOT be silently
    // promoted, and must land in `output_config.effort` on the request.
    assert!(AnthropicProvider::model_supports_output_effort(model));
    assert_eq!(
        AnthropicProvider::default_reasoning_effort_for_model(model).as_deref(),
        Some("low"),
    );
    // Opus 5.5 is jcode's default Claude model and also defaults to `low`.
    assert_eq!(
        AnthropicProvider::default_reasoning_effort_for_model("claude-opus-5-5").as_deref(),
        Some("low"),
    );
    assert_eq!(
        AnthropicProvider::normalize_reasoning_effort("low").as_deref(),
        Some("low"),
    );
    // Downward selection is never clamped upward toward the model default.
    assert_eq!(
        AnthropicProvider::actual_effort_for_model(model, "low"),
        "low",
    );
    assert_eq!(
        AnthropicProvider::store_effort_for_model(model, "low"),
        "low",
    );

    let provider = AnthropicProvider::new();
    *provider
        .model
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = model.to_string();
    provider.set_reasoning_effort("low").unwrap();
    assert_eq!(provider.reasoning_effort().as_deref(), Some("low"));

    let (thinking, output_config, _temp) =
        provider.build_reasoning_request_parts_inner(model, true, false);
    assert_eq!(
        output_config
            .expect("explicit low effort should set output_config")
            .effort,
        "low",
    );
    thinking
}

pub(super) fn assert_swarm_budgets(provider: &AnthropicProvider) {
    for mode in ["swarm"] {
        *provider.reasoning_effort.write().unwrap() = Some(mode.to_string());
        for (effort, budget) in [
            ("minimal", 1_024),
            ("low", 1_024),
            ("medium", 4_096),
            ("high", 8_192),
            ("max", 16_384),
        ] {
            let (thinking, output, temperature) = provider
                .build_reasoning_request_parts_with_effort(
                    "claude-opus-4-5",
                    true,
                    true,
                    Some(effort),
                );
            assert!(
                matches!(thinking, Some(ApiThinking::Enabled { budget_tokens }) if budget_tokens == budget)
            );
            assert_eq!(
                output.unwrap().effort,
                if effort == "minimal" {
                    "low"
                } else if effort == "max" {
                    "high"
                } else {
                    effort
                }
            );
            assert_eq!(temperature, None);
        }
        let (thinking, output, _) = provider.build_reasoning_request_parts_with_effort(
            "claude-opus-4-8",
            false,
            true,
            Some("low"),
        );
        assert!(matches!(thinking, Some(ApiThinking::Adaptive { .. })));
        assert_eq!(output.unwrap().effort, "low");
        for model in ["claude-opus-4-8", "claude-opus-4-5"] {
            let (thinking, output, temperature) =
                provider.build_reasoning_request_parts_with_effort(model, true, true, Some("none"));
            assert!(thinking.is_none());
            assert!(output.is_none());
            assert_eq!(temperature, Some(1.0));
        }
        assert_eq!(provider.stored_reasoning_effort().as_deref(), Some(mode));
    }
    assert_eq!(
        AnthropicProvider::manual_thinking_budget("max", 8_192),
        Some(8_191)
    );
    assert_eq!(
        AnthropicProvider::manual_thinking_budget("low", 1_024),
        None
    );
}

pub(super) fn assert_config_child(test: &str) {
    let output = jcode_env::command(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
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
}

pub(super) fn assert_config_effort(provider: &AnthropicProvider) {
    for mode in ["swarm"] {
        *provider.reasoning_effort.write().unwrap() = Some(mode.into());
        for model in ["claude-opus-4-8", "claude-opus-4-5"] {
            let (thinking, output, temperature) =
                provider.build_reasoning_request_parts_inner(model, true, true);
            if mode == "swarm" {
                assert_eq!(output.unwrap().effort, "low");
                assert_eq!(temperature, None);
                if model == "claude-opus-4-5" {
                    assert!(matches!(
                        thinking,
                        Some(ApiThinking::Enabled {
                            budget_tokens: 1_024
                        })
                    ));
                } else {
                    assert!(matches!(thinking, Some(ApiThinking::Adaptive { .. })));
                }
            } else {
                assert!(thinking.is_none());
                assert!(output.is_none());
                assert_eq!(temperature, Some(1.0));
            }
        }
        assert_eq!(provider.stored_reasoning_effort().as_deref(), Some(mode));
    }
}

pub(super) fn assert_request_variants(provider: &AnthropicProvider, model: &str) {
    for is_oauth in [false, true] {
        for show_thinking in [false, true] {
            for effort in [None, Some("none"), Some("low"), Some("xhigh"), Some("max")] {
                let (thinking, output_config, temperature) = provider
                    .build_reasoning_request_parts_with_effort(
                        model,
                        is_oauth,
                        show_thinking,
                        effort,
                    );
                let request = ApiRequest {
                    model: model.to_string(),
                    max_tokens: jcode_provider_core::anthropic::anthropic_max_output_tokens(model),
                    system: None,
                    messages: vec![],
                    tools: None,
                    metadata: None,
                    thinking,
                    output_config,
                    temperature,
                    service_tier: None,
                    stream: true,
                };
                let value = serde_json::to_value(&request).unwrap();
                assert_eq!(value["thinking"]["type"], "adaptive");
                assert_eq!(value["thinking"]["display"], "summarized");
                assert_eq!(
                    value["thinking"]["block_binding"]["prefix_mismatch_behavior"],
                    "drop_block"
                );
                assert_eq!(value["max_tokens"], 128_000);
                assert!(value.get("temperature").is_none());
                assert!(value.get("tool_choice").is_none());
                match effort {
                    None => assert!(value.get("output_config").is_none()),
                    Some("none") => assert_eq!(value["output_config"]["effort"], "low"),
                    Some(effort) => assert_eq!(value["output_config"]["effort"], effort),
                }
            }
        }
    }
}

pub(super) fn assert_empty_replay(provider: &AnthropicProvider, is_oauth: bool) {
    let blocks = provider.format_content_blocks(
        &[ContentBlock::AnthropicThinking {
            thinking: String::new(),
            signature: "model-and-prefix-bound-signature".to_string(),
        }],
        is_oauth,
    );
    assert_eq!(
        serde_json::to_value(blocks).unwrap(),
        serde_json::json!([{
            "type": "thinking", "thinking": "", "signature": "model-and-prefix-bound-signature"
        }])
    );
}
