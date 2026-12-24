// Purpose: Check that chat usage frames report inclusive prompt tokens with cached and written subsets once.
// Invariants: A nested cache write is counted once and usage with only cache creation is not dropped.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/stream_tests/usage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// └── crates/jcode-provider-openrouter/src/stream_tests.rs
// Inbound consuming file tree:
// crates/jcode-provider-openrouter/src/stream_tests/usage.rs
// └── crates/jcode-provider-openrouter/src/stream_tests.rs
use super::*;

#[test]
fn chat_completions_usage_keeps_inclusive_prompt_tokens_and_cached_subset() {
    // Consumers subtract the subset (see uncached_input_tokens_from_usage).
    let mut stream = test_stream();
    stream.buffer = "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":5,\"total_tokens\":105,\"prompt_tokens_details\":{\"cached_tokens\":80}}}\n\n".to_string();
    let mut events = Vec::new();
    while let Some(event) = stream.parse_next_event() {
        events.push(event);
    }
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::TokenUsage {
            input_tokens: Some(100),
            output_tokens: Some(5),
            cache_read_input_tokens: Some(80),
            cache_creation_input_tokens: None,
        }
    )));
}

#[test]
fn nested_cache_writes_are_a_single_subset_of_prompt_tokens() {
    for extra in ["", ",\"cache_creation_input_tokens\":7"] {
        let mut stream = test_stream();
        stream.buffer = format!(
            r#"data: {{"usage":{{"prompt_tokens":100,"completion_tokens":10,"prompt_tokens_details":{{"cached_tokens":30,"cache_write_tokens":7}}{extra}}}}}

"#
        );
        assert!(matches!(
            stream.parse_next_event(),
            Some(StreamEvent::TokenUsage {
                input_tokens: Some(100),
                output_tokens: Some(10),
                cache_read_input_tokens: Some(30),
                cache_creation_input_tokens: Some(7),
            })
        ));
    }
}

#[test]
fn cache_creation_only_usage_is_not_dropped() {
    for tokens in [0, 3000] {
        let mut stream = test_stream();
        stream.buffer =
            format!("data: {{\"usage\":{{\"cache_creation_input_tokens\":{tokens}}}}}\n\n");
        assert!(matches!(
            stream.parse_next_event(),
            Some(StreamEvent::TokenUsage {
                input_tokens: None,
                output_tokens: None,
                cache_read_input_tokens: None,
                cache_creation_input_tokens: Some(actual),
            }) if actual == tokens
        ));
        assert!(stream.parse_next_event().is_none());
    }
}
