// Purpose: Check retryable error patterns, output token overrides, hosted image tools and cache defaults.
// Invariants: OAuth must omit API cache retention controls and Codex models must omit hosted image generation.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/request_options.rs
// ├── crates/jcode-base/src/provider/openai.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_options.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/responses_input.rs
// └── external: serde_json [test]

#[test]
fn test_openai_retryable_error_patterns() {
    assert!(is_retryable_error(
        "stream disconnected before completion: transport error"
    ));
    assert!(is_retryable_error(
        "falling back from websockets to https transport. stream disconnected before completion"
    ));
    assert!(is_retryable_error(
        "OpenAI HTTPS stream ended before message completion marker"
    ));
    // TLS transport errors must be retryable (previously omitted from the
    // OpenAI-specific list, causing immediate user-facing failures).
    assert!(is_retryable_error(
        "stream error: io error: received fatal alert: badrecordmac"
    ));
    assert!(is_retryable_error("io error: broken pipe (os error 32)"));
    assert!(is_retryable_error("connection aborted"));
}

#[test]
fn test_parse_max_output_tokens_defaults_to_safe_value() {
    assert_eq!(
        OpenAIProvider::parse_max_output_tokens(None),
        Some(DEFAULT_MAX_OUTPUT_TOKENS)
    );
    assert_eq!(
        OpenAIProvider::parse_max_output_tokens(Some("")),
        Some(DEFAULT_MAX_OUTPUT_TOKENS)
    );
}

#[test]
fn test_parse_max_output_tokens_allows_disable_and_override() {
    assert_eq!(OpenAIProvider::parse_max_output_tokens(Some("0")), None);
    assert_eq!(
        OpenAIProvider::parse_max_output_tokens(Some("32768")),
        Some(32768)
    );
    assert_eq!(
        OpenAIProvider::parse_max_output_tokens(Some("not-a-number")),
        Some(DEFAULT_MAX_OUTPUT_TOKENS)
    );
}

#[test]
fn test_build_response_request_for_gpt_5_4_1m_uses_base_model_without_extra_flags() {
    let request = build_test_response_request(
        "gpt-5.4",
        true,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        Some("xhigh"),
        Some("unused"),
        Some("unused"),
        None,
        None,
    );

    assert_eq!(request["model"], serde_json::json!("gpt-5.4"));
    assert!(request.get("model_context_window").is_none());
    assert!(request.get("max_output_tokens").is_none());
    assert_eq!(request["prompt_cache_key"], "unused");
    assert!(request.get("prompt_cache_retention").is_none());
    assert_eq!(
        request["reasoning"],
        serde_json::json!({ "effort": "xhigh", "summary": "auto" })
    );
    assert_eq!(request["service_tier"], serde_json::json!("unused"));
    assert!(
        request["tools"]
            .as_array()
            .expect("tools should be an array")
            .contains(&serde_json::json!({ "type": "image_generation" }))
    );
}

#[test]
fn test_build_response_request_omits_image_generation_for_codex_models() {
    // Codex models reject the hosted image_generation tool, so it must not be
    // attached even in ChatGPT mode (issue #369).
    let request = build_test_response_request(
        "gpt-5.3-codex",
        true,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        None,
        None,
        None,
        None,
    );

    assert!(
        !request["tools"]
            .as_array()
            .expect("tools should be an array")
            .contains(&serde_json::json!({ "type": "image_generation" })),
        "codex models must not receive the image_generation tool"
    );
}

#[test]
fn test_build_response_request_keeps_image_generation_for_non_codex_chatgpt_models() {
    let request = build_test_response_request(
        "gpt-5.5",
        true,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        None,
        None,
        None,
        None,
    );

    assert!(
        request["tools"]
            .as_array()
            .expect("tools should be an array")
            .contains(&serde_json::json!({ "type": "image_generation" })),
        "non-codex ChatGPT models should still receive image_generation"
    );
}

#[test]
fn test_build_response_request_omits_long_context_for_plain_gpt_5_4() {
    let request = build_test_response_request(
        "gpt-5.4",
        true,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        None,
        None,
        None,
        None,
    );

    assert!(request.get("model_context_window").is_none());
}

#[test]
fn test_build_response_request_uses_default_30m_cache_for_gpt_5_6() {
    let request = build_test_response_request(
        "gpt-5.6-sol",
        false,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        None,
        None,
        None,
        None,
    );

    assert!(request.get("prompt_cache_retention").is_none());
    assert!(request.get("prompt_cache_options").is_none());
}

#[test]
fn test_build_response_request_defaults_extended_cache_retention_for_gpt_5_5() {
    let request = build_test_response_request(
        "gpt-5.5",
        false,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        None,
        None,
        None,
        None,
    );

    assert_eq!(request["prompt_cache_retention"], serde_json::json!("24h"));
    assert_eq!(
        request["max_output_tokens"],
        serde_json::json!(DEFAULT_MAX_OUTPUT_TOKENS)
    );
}

#[test]
fn test_build_response_request_respects_configured_cache_retention() {
    let request = build_test_response_request(
        "gpt-5.4",
        false,
        Some(DEFAULT_MAX_OUTPUT_TOKENS),
        None,
        None,
        None,
        Some("in_memory"),
        None,
    );

    assert_eq!(
        request["prompt_cache_retention"],
        serde_json::json!("in_memory")
    );
}

#[test]
fn test_build_response_request_cache_policy_matches_shared_ttl() {
    for (model, retention, expected_field, expected_ttl) in [
        ("gpt-5.6-sol", None, None, 1800),
        ("gpt-5.6-sol", Some("24h"), None, 1800),
        ("gpt-6-astra", Some("in_memory"), None, 1800),
        ("gpt-5.5", None, Some("24h"), 1800),
        ("gpt-5.4", Some("in_memory"), Some("in_memory"), 300),
        ("gpt-4.1", None, Some("24h"), 1800),
        ("gpt-5-codex", None, Some("24h"), 1800),
        ("gpt-4o", None, None, 300),
    ] {
        let request =
            build_test_response_request(model, false, None, None, None, None, retention, None);
        assert_eq!(
            request
                .get("prompt_cache_retention")
                .and_then(Value::as_str),
            expected_field,
            "{model}"
        );
        assert_eq!(
            jcode_base::provider::openai::prompt_cache_ttl_for_model(Some(model), retention),
            expected_ttl,
            "{model}"
        );
    }
}

#[test]
fn test_oauth_requests_never_send_api_cache_retention_controls() {
    for model in ["gpt-5.4", "gpt-5.5", "gpt-5.6-sol", "gpt-6-astra"] {
        for retention in [None, Some("24h"), Some("in_memory")] {
            let request = build_test_response_request(
                model,
                true,
                None,
                None,
                None,
                Some("cache-key"),
                retention,
                None,
            );
            assert_eq!(request["prompt_cache_key"], "cache-key", "{model}");
            assert!(request.get("prompt_cache_retention").is_none(), "{model}");
            assert!(request.get("prompt_cache_options").is_none(), "{model}");
        }
    }
}
