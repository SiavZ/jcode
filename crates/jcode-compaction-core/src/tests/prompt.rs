// Purpose: Check summary coverage, tool pairing, token estimates, semantic selection and native search output.
// Invariants: Keep split and inclusive cache accounting distinct and verify encrypted summary clones share storage.
// Outbound module/file tree:
// crates/jcode-compaction-core/src/tests/prompt.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-compaction-core/src/prompt.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn reusable_cache_boundary_excludes_only_split_uncached_tail() {
    for provider in ["Claude", "anthropic", "unknown"] {
        assert_eq!(
            reusable_cache_tokens_from_usage(provider, 2_482, Some(615_629), Some(1_375)),
            617_004
        );
    }
    for provider in ["openai", "openai-api", "codex"] {
        assert_eq!(
            reusable_cache_tokens_from_usage(provider, 619_486, Some(615_629), Some(1_375)),
            619_486
        );
    }
    assert_eq!(
        reusable_cache_tokens_from_usage("Claude", 2_482, Some(0), Some(0)),
        0
    );
    assert_eq!(
        reusable_cache_tokens_from_usage("Claude", 0, Some(615_629), Some(1_375)),
        617_004
    );
}

#[test]
fn compaction_text_keeps_native_search_query_and_urls() {
    let messages = vec![Message {
        role: Role::Assistant,
        content: vec![
            ContentBlock::ProviderNative {
                provider: "anthropic".to_string(),
                item: serde_json::json!({"type": "server_tool_use", "id": "srvtoolu_1",
                    "name": "web_search", "input": {"query": "rust news"}}),
            },
            ContentBlock::ProviderNative {
                provider: "anthropic".to_string(),
                item: serde_json::json!({"type": "web_search_tool_result",
                    "tool_use_id": "srvtoolu_1", "content": [{"type": "web_search_result",
                    "url": "https://blog.rust-lang.org/", "title": "Rust Blog",
                    "encrypted_content": "ENC"}]}),
            },
        ]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let text = build_compaction_conversation_text(&messages, None);
    assert!(text.contains("rust news"), "{text}");
    assert!(text.contains("https://blog.rust-lang.org/"), "{text}");
    assert!(!text.contains("ENC"), "{text}");
}

#[test]
fn checked_prompt_tokens_reject_overflow_and_impossible_subsets() {
    for (provider, input, read, write, expected) in [
        ("anthropic", 0, 5, 2, Some(7)),
        ("bedrock", u64::MAX, 1, 0, None),
        ("openrouter", 100, 60, 40, Some(100)),
        ("openai", 100, 60, 41, None),
        ("gemini", 0, 0, 0, Some(0)),
        ("openai", u64::MAX, u64::MAX, 1, None),
        ("worker", 100, 80, 0, None),
        ("worker", 100, 80, 5, None),
        ("worker", 100, 0, 0, Some(100)),
    ] {
        assert_eq!(
            checked_prompt_tokens(provider, input, Some(read), Some(write)),
            expected
        );
    }
}

#[test]
fn effective_context_split_accounting_adds_cache_counters() {
    // Anthropic-style: input is the uncached remainder.
    assert_eq!(
        effective_context_tokens_from_usage("anthropic", 10_000, Some(300_000), Some(5_000)),
        315_000
    );
    assert_eq!(
        effective_context_tokens_from_usage("Claude", 10_000, Some(300_000), None),
        310_000
    );
}

#[test]
fn effective_context_subset_accounting_does_not_double_count() {
    for name in [
        "OpenRouter",
        "openai-compatible:anthropic",
        "Azure OpenAI",
        "opencode-go",
    ] {
        assert_eq!(
            effective_context_tokens_from_usage(name, 100, Some(40), Some(25)),
            100
        );
        assert_eq!(
            reusable_cache_tokens_from_usage(name, 100, Some(40), Some(25)),
            100
        );
    }
    assert_eq!(
        effective_context_tokens_from_usage("AWS Bedrock", 100, Some(40), None),
        140
    );
    assert_eq!(
        reusable_cache_tokens_from_usage("bedrock", 100, Some(40), None),
        40
    );
    // OpenAI-style: prompt_tokens already includes cached tokens.
    assert_eq!(
        effective_context_tokens_from_usage("openai", 400_000, Some(390_000), None),
        400_000
    );
    assert_eq!(
        effective_context_tokens_from_usage("openai-api", 10_000, Some(6_000), Some(2_000)),
        10_000
    );
    // No cache info at all: pass through.
    assert_eq!(
        effective_context_tokens_from_usage("opencode-go", 396_000, None, None),
        396_000
    );
}

#[test]
fn native_counters_distinguish_context_uncached_input_and_reusable_cache() {
    for (provider, input, read, write, context, fresh, reusable) in [
        ("OpenRouter:anthropic", 100, 60, 10, 100, 30, 100),
        ("openai-compatible:claude", 100, 60, 10, 100, 30, 100),
        ("gemini", 100, 60, 10, 100, 30, 100),
        ("copilot", 10, 60, 10, 10, 0, 10),
        ("Bedrock", 100, 60, 0, 160, 100, 60),
        ("claude-code", 100, 60, 0, 160, 100, 60),
        ("anthropic", u64::MAX, 60, 10, u64::MAX, u64::MAX, 70),
        ("unknown", 1, u64::MAX, 1, u64::MAX, 1, u64::MAX),
    ] {
        let (read, write) = (Some(read), Some(write));
        assert_eq!(
            (
                effective_context_tokens_from_usage(provider, input, read, write),
                uncached_input_tokens_from_usage(provider, input, read, write),
                reusable_cache_tokens_from_usage(provider, input, read, write),
            ),
            (context, fresh, reusable),
            "{provider}"
        );
    }
}

#[test]
fn effective_context_infers_split_accounting_from_counter_shape() {
    // cache_read > input implies input can't already contain it.
    assert_eq!(
        effective_context_tokens_from_usage("unknown", 10_000, Some(500_000), None),
        510_000
    );
    // Any cache_creation implies split accounting.
    assert_eq!(
        effective_context_tokens_from_usage("unknown", 10_000, Some(2_000), Some(1_000)),
        13_000
    );
}

#[test]
fn uncached_input_drops_cache_only_from_subset_accounting() {
    // OpenAI Responses/Chat Completions: input 100 already contains 80 cached.
    for provider in ["OpenAI", "openai-api", "codex", "openrouter"] {
        assert_eq!(
            uncached_input_tokens_from_usage(provider, 100, Some(80), None),
            20,
            "{provider}"
        );
    }
    assert_eq!(
        uncached_input_tokens_from_usage("openai", 100, Some(60), Some(30)),
        10
    );
    // Anthropic reports the uncached remainder directly.
    assert_eq!(
        uncached_input_tokens_from_usage("anthropic", 20, Some(80), Some(5)),
        20
    );
    assert_eq!(
        uncached_input_tokens_from_usage("openai", 100, None, None),
        100
    );
}

#[test]
fn effective_context_zero_uncached_input_preserves_cached_prompt() {
    assert_eq!(
        effective_context_tokens_from_usage("anthropic", 0, Some(300_000), Some(5_000)),
        305_000
    );
}

#[test]
fn builds_compaction_prompt_with_summary_and_truncated_tool_result() {
    let summary = Summary {
        text: "prior work".to_string(),
        openai_encrypted_content: None,
        covers_up_to_turn: 1,
        original_turn_count: 1,
    };
    let message = Message::user("hello");
    let prompt = build_compaction_prompt(&[message], Some(&summary), 10_000);
    assert!(prompt.contains("## Previous Summary"));
    assert!(prompt.contains("prior work"));
    assert!(prompt.contains("**User:**"));
    assert!(prompt.contains(SUMMARY_PROMPT));
}

#[test]
fn compaction_prompt_reserves_summary_and_focus_before_selecting_whole_messages() {
    let summary = Summary {
        text: "PRIOR 📌".into(),
        openai_encrypted_content: None,
        covers_up_to_turn: 1,
        original_turn_count: 1,
    };
    let messages = [Message::user("FIRST 🦀"), Message::user("LAST")];
    let build = |messages: &[Message], budget| {
        build_compaction_prompt_with_coverage(messages, Some(&summary), budget, Some("FOCUS"))
    };
    let (full, covered) = build(&messages, 16_000);
    assert_eq!(covered, 2);
    assert!(full.contains("LAST"));
    let (first, _) = build(&messages[..1], 16_000);
    assert!(first.contains("PRIOR 📌"));
    assert!(first.contains("FIRST 🦀"));
    assert!(first.ends_with("FOCUS"));
    for budget in [0, SUMMARY_PROMPT.len(), first.len() - 1] {
        assert_eq!(build(&messages, budget), (String::new(), 0));
    }
    assert_eq!(build(&messages, first.len()), (first, 1));
    assert_eq!(build(&messages, full.len()), (full, 2));
}

#[test]
fn truncates_on_utf8_boundary() {
    assert_eq!(truncate_str_boundary("éabc", 1), "");
    assert_eq!(truncate_str_boundary("éabc", 2), "é");
}

#[test]
fn mean_embedding_is_normalized() {
    let a = vec![1.0, 0.0];
    let b = vec![0.0, 1.0];
    let mean = mean_embedding(&[&a, &b], 2);
    let norm = (mean[0] * mean[0] + mean[1] * mean[1]).sqrt();
    assert!((norm - 1.0).abs() < 0.0001);
}

#[test]
fn safe_cutoff_keeps_tool_use_with_tool_result() {
    let tool_use = Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: "call_1".to_string(),
            name: "read".to_string(),
            input: serde_json::json!({"file":"src/lib.rs"}),
            thought_signature: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    };
    let tool_result = Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "call_1".to_string(),
            content: "ok".to_string(),
            is_error: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    };
    let messages = vec![
        Message::user("old"),
        tool_use,
        tool_result,
        Message::user("new"),
    ];

    assert_eq!(safe_compaction_cutoff(&messages, 2), 1);
    let budget = build_compaction_prompt(&messages[..2], None, 10_000).len();
    let (prompt, covered) = build_compaction_prompt_with_coverage(&messages, None, budget, None);
    assert_eq!(covered, 1);
    assert_eq!(
        prompt,
        build_compaction_prompt(&messages[..1], None, budget)
    );
}

#[test]
fn estimates_tokens_with_large_budget_overhead() {
    let summary = Summary {
        text: "abcd".repeat(100),
        openai_encrypted_content: None,
        covers_up_to_turn: 1,
        original_turn_count: 1,
    };

    assert_eq!(estimate_compaction_tokens(Some(&summary), 0, 1000), 100);
    assert_eq!(
        estimate_compaction_tokens(Some(&summary), 0, DEFAULT_TOKEN_BUDGET),
        100 + SYSTEM_OVERHEAD_TOKENS
    );
}

#[test]
fn image_token_cost_is_bounded_not_base64_length() {
    // Regression: a large base64 image payload must not be counted as ~len/4
    // tokens. Doing so inflated the estimate ~100x and caused repeated
    // back-to-back compactions.
    let huge_base64 = "A".repeat(1_400_000);
    let mut image_msg = Message::user("");
    image_msg.content = vec![ContentBlock::Image {
        media_type: "image/png".to_string(),
        data: huge_base64.clone(),
    }]
    .into();

    let chars = message_char_count(&image_msg);
    // Flat per-image cost in char-equivalents, far below the raw payload.
    assert_eq!(chars, IMAGE_TOKEN_COST * CHARS_PER_TOKEN);
    assert!(
        chars < huge_base64.len() / 10,
        "image should not be charged anywhere near its base64 length"
    );

    // The token estimate for four such images stays small.
    let tokens = estimate_compaction_tokens_from_chars(chars * 4, DEFAULT_TOKEN_BUDGET);
    assert!(
        tokens < SYSTEM_OVERHEAD_TOKENS + 4 * IMAGE_TOKEN_COST + 10,
        "four images should cost ~{} tokens, got {}",
        SYSTEM_OVERHEAD_TOKENS + 4 * IMAGE_TOKEN_COST,
        tokens
    );
}

#[test]
fn summary_clone_shares_encrypted_body_when_text_changes() {
    let body: std::sync::Arc<str> = "encrypted-body-".repeat(128 * 1024).into();
    let summary = Summary {
        text: "original summary".into(),
        openai_encrypted_content: Some(body.clone()),
        covers_up_to_turn: 3,
        original_turn_count: 7,
    };
    let mut cloned = summary.clone();
    cloned.text.push_str(" changed");
    assert!(std::sync::Arc::ptr_eq(
        &body,
        cloned.openai_encrypted_content.as_ref().unwrap()
    ));
    assert_eq!(summary.text, "original summary");
    cloned.openai_encrypted_content = None;
    assert!(std::sync::Arc::ptr_eq(
        &body,
        summary.openai_encrypted_content.as_ref().unwrap()
    ));
}

#[test]
fn openai_native_compaction_cost_is_bounded_not_ciphertext_length() {
    // Regression: a 1.1M-char encrypted payload was estimated at ~285k
    // tokens, so compaction reported 294k -> 303k while the provider saw
    // 219k -> 34k.
    let summary = Summary {
        text: String::new(),
        openai_encrypted_content: Some("x".repeat(1_141_900).into()),
        covers_up_to_turn: 229,
        original_turn_count: 229,
    };
    assert_eq!(
        estimate_compaction_tokens(Some(&summary), 0, DEFAULT_TOKEN_BUDGET),
        OPENAI_COMPACTION_TOKEN_COST + SYSTEM_OVERHEAD_TOKENS
    );

    let mut msg = Message::user("");
    msg.content = vec![ContentBlock::OpenAICompaction {
        encrypted_content: "x".repeat(1_141_900),
    }]
    .into();
    assert_eq!(
        message_char_count(&msg),
        OPENAI_COMPACTION_TOKEN_COST * CHARS_PER_TOKEN
    );
}

#[test]
fn builds_semantic_text_from_relevant_content() {
    let message = Message {
        role: Role::User,
        content: vec![
            ContentBlock::Text {
                text: "hello world".to_string(),
                cache_control: None,
            },
            ContentBlock::ToolResult {
                tool_use_id: "call_1".to_string(),
                content: "tool output".to_string(),
                is_error: None,
            },
        ]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    };

    assert_eq!(semantic_message_text(&message), "hello world");
    assert_eq!(semantic_goal_text(&[message]), "hello world tool output");
    assert_eq!(semantic_cache_key("stable"), semantic_cache_key("stable"));
}
