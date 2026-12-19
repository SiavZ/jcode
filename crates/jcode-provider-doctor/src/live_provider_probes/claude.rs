// Purpose: Validate Claude responses and a tool-result continuation through the Anthropic runtime.
// Invariants: Pin the model, require clean completion and combine usage from both tool turns.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/claude.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/native.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/stream.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/claude.rs
// └── crates/jcode-provider-doctor/src/live_provider_probes.rs
use super::native::run_live_native_provider_reasoning_smoke;
use super::stream::*;
use anyhow::{Context, ensure};
use jcode_base::message::ToolDefinition;
use jcode_base::message::{ContentBlock, Message, Role};
use jcode_base::provider::Provider;
use jcode_provider_anthropic_runtime::AnthropicProvider;

// ---------------------------------------------------------------------------
// Native Claude (Anthropic Messages API) probes
// ---------------------------------------------------------------------------
//
// Unlike the OpenAI-compatible probes above, these drive the production
// `AnthropicProvider` runtime directly. That runtime resolves OAuth/API-key
// credentials, runs the Claude Code OAuth preflight, shapes the Messages-API
// request (system identity, thinking config, tool-name remapping), and
// translates the SSE stream into `StreamEvent`s. Exercising it here means
// `provider-doctor claude` validates the real subscription path instead of a
// parallel HTTP re-implementation that could silently drift.

/// A small wrapper so the doctor can build a provider once and reuse it across
/// the chat/stream/tool stages (each stage opens its own request).
fn build_native_claude_provider(model: &str) -> anyhow::Result<AnthropicProvider> {
    let provider = AnthropicProvider::new();
    provider
        .set_model(model)
        .with_context(|| format!("select Claude model `{model}` for native probe"))?;
    Ok(provider)
}

/// Stage: non-streaming chat completion.
///
/// The native runtime always streams, so "non-streaming" here means "a single
/// turn that produces a coherent final answer". We assert the model returned
/// text and reached a clean end-of-message.
pub async fn run_live_claude_native_smoke(
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    let provider = build_native_claude_provider(model)?;
    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "Reply with exactly AUTH_TEST_OK and nothing else.".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let system = "You are a live provider smoke test. Answer with the exact requested token only.";
    let outcome = consume_native_stream(
        &provider,
        &messages,
        &[],
        system,
        std::time::Duration::from_secs(60),
    )
    .await?;

    ensure!(
        outcome.saw_message_end,
        "native Claude smoke ended without a message_end event ({})",
        outcome.diagnostics()
    );
    ensure!(
        outcome.text.contains("AUTH_TEST_OK"),
        "native Claude smoke returned unexpected content: {:?} ({})",
        jcode_base::util::truncate_str(outcome.text.trim(), 200),
        outcome.diagnostics()
    );

    let mut stage = jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::NON_STREAMING_CHAT_COMPLETION,
    )
    .with_duration_ms(started.elapsed().as_millis() as u64)
    .with_evidence("model", serde_json::json!(model))
    .with_evidence("matched_expected_content", serde_json::json!(true))
    .with_evidence("stop_reason", serde_json::json!(outcome.stop_reason));
    if let Some(usage) = outcome.usage_evidence() {
        stage = stage.with_evidence("usage", usage);
    }
    Ok(stage)
}

/// Stage: streaming chat completion.
///
/// Asserts the runtime delivered the answer incrementally (multiple text
/// deltas) rather than as a single blob, which is the property the streaming
/// checkpoint exists to guard.
pub async fn run_live_claude_native_stream_smoke(
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    let provider = build_native_claude_provider(model)?;
    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "Without using any tools, write the numbers 1 through 5, each on its own \
                   line, then write STREAM_TEST_OK on the final line. Respond with plain text \
                   only and do not call any tool."
                .to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let system = "You are a live provider streaming smoke test. Follow the instructions exactly \
                  and never call a tool; reply with plain streamed text only.";

    // The OAuth runtime always injects the Claude Code tool set, so a task-like
    // prompt can occasionally make the model emit a `tool_use` turn (0 text
    // deltas) instead of streamed text. The prompt forbids tools, but the model
    // is non-deterministic, so retry a few times before declaring failure.
    const MAX_ATTEMPTS: usize = 3;
    let mut outcome = NativeClaudeStreamOutcome::default();
    let mut attempts = 0usize;
    let mut last_err: Option<String> = None;
    while attempts < MAX_ATTEMPTS {
        attempts += 1;
        let candidate = consume_native_stream(
            &provider,
            &messages,
            &[],
            system,
            std::time::Duration::from_secs(90),
        )
        .await?;

        let ok = candidate.saw_message_end
            && candidate.chunk_count > 0
            && candidate.text.contains("STREAM_TEST_OK");
        outcome = candidate;
        if ok {
            break;
        }
        last_err = Some(format!(
            "attempt {attempts}/{MAX_ATTEMPTS}: {}",
            outcome.diagnostics()
        ));
    }

    ensure!(
        outcome.saw_message_end,
        "native Claude stream smoke ended without a message_end event ({})",
        outcome.diagnostics()
    );
    ensure!(
        outcome.chunk_count > 0,
        "native Claude stream smoke produced no streamed text deltas after {attempts} attempt(s) ({}); last: {}",
        outcome.diagnostics(),
        last_err.as_deref().unwrap_or("n/a")
    );
    ensure!(
        outcome.text.contains("STREAM_TEST_OK"),
        "native Claude stream smoke returned unexpected content: {:?} ({})",
        jcode_base::util::truncate_str(outcome.text.trim(), 200),
        outcome.diagnostics()
    );

    let mut stage = jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::STREAMING_CHAT_COMPLETION,
    )
    .with_duration_ms(started.elapsed().as_millis() as u64)
    .with_evidence("model", serde_json::json!(model))
    .with_evidence("chunk_count", serde_json::json!(outcome.chunk_count))
    .with_evidence("attempts", serde_json::json!(attempts))
    .with_evidence(
        "thinking_chunk_count",
        serde_json::json!(outcome.thinking_chunk_count),
    )
    .with_evidence("total_events", serde_json::json!(outcome.total_events))
    .with_evidence("matched_expected_content", serde_json::json!(true))
    .with_evidence("stop_reason", serde_json::json!(outcome.stop_reason));
    if let Some(usage) = outcome.usage_evidence() {
        stage = stage.with_evidence("usage", usage);
    }
    Ok(stage)
}

/// Stage: tool-call parse + execution loop + result follow-up.
///
/// Runs a full two-turn round-trip:
///   1. Ask the model to call a tool; assert it emits a parseable `tool_use`.
///   2. Feed a synthetic `tool_result` back; assert the model consumes it and
///      produces a coherent final answer.
///
/// This single round-trip is the evidence for the `tool_call_parse`,
/// `tool_execution_loop`, `tool_result_followup`, and `real_jcode_tool_smoke`
/// checkpoints (mirroring how the OpenAI-compatible tool probe derives all
/// four from one exchange).
pub async fn run_live_claude_native_tool_smoke(
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    let provider = build_native_claude_provider(model)?;

    // The OAuth runtime replaces caller-supplied tools with the fixed Claude
    // Code tool set, so target a built-in tool (`read`) that exists in both the
    // OAuth and API-key tool surfaces. The API-key path uses the schema we send
    // here directly.
    let tool_name = "read";
    let tools = vec![ToolDefinition {
        name: tool_name.to_string(),
        description: "Reads a file from the local filesystem.".to_string(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {"file_path": {"type": "string"}},
            "required": ["file_path"],
            "additionalProperties": false
        }),
        defer_loading: false,
    }];
    let system = "You are a live provider tool smoke test. When asked to read a file, you MUST \
                  call the read tool with the given path. Do not answer in text first.";

    let first_turn = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "Read the file at /tmp/auth_tool_probe.txt using the read tool. \
                   Call the tool now; do not answer in text."
                .to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let first = consume_native_stream(
        &provider,
        &first_turn,
        &tools,
        system,
        std::time::Duration::from_secs(90),
    )
    .await?;

    ensure!(
        !first.tool_calls.is_empty(),
        "native Claude tool smoke produced no tool call (stop_reason={:?}, text={:?})",
        first.stop_reason,
        jcode_base::util::truncate_str(first.text.trim(), 200)
    );
    let tool_call = first.tool_calls[0].clone();
    ensure!(
        tool_call.name == tool_name,
        "native Claude tool smoke called unexpected tool {:?} (expected {tool_name})",
        tool_call.name
    );
    let parsed_arguments = jcode_base::message::ToolCall::parse_streamed_input_to_object(
        if tool_call.input_json.trim().is_empty() {
            "{}"
        } else {
            tool_call.input_json.trim()
        },
    );
    ensure!(
        parsed_arguments.is_object(),
        "native Claude tool smoke produced non-object tool arguments: {:?}",
        tool_call.input_json
    );

    // Second turn: replay the assistant's tool_use and answer it with a
    // synthetic tool_result, then assert the model produces a final answer that
    // consumes the result. This is the `tool_result_followup` evidence.
    let mut followup = first_turn.clone();
    followup.push(Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: tool_call.id.clone(),
            name: tool_call.name.clone(),
            input: parsed_arguments.clone(),
            thought_signature: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    });
    followup.push(Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: tool_call.id.clone(),
            content: "TOOL_RESULT_TOKEN=42. Report this token back to confirm you read it."
                .to_string(),
            is_error: Some(false),
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    });

    let second = consume_native_stream(
        &provider,
        &followup,
        &tools,
        system,
        std::time::Duration::from_secs(90),
    )
    .await?;

    ensure!(
        second.saw_message_end,
        "native Claude tool follow-up ended without a message_end event"
    );
    ensure!(
        second.text.contains("42"),
        "native Claude tool follow-up did not reflect the tool result token: {:?}",
        jcode_base::util::truncate_str(second.text.trim(), 200)
    );

    // Total usage spans both turns so spend accounting reflects the full
    // round-trip.
    let total_input = first.input_tokens + second.input_tokens;
    let total_output = first.output_tokens + second.output_tokens;
    let mut stage = jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::TOOL_CALL_PARSE,
    )
    .with_duration_ms(started.elapsed().as_millis() as u64)
    .with_evidence("model", serde_json::json!(model))
    .with_evidence("tool_name", serde_json::json!(tool_call.name))
    .with_evidence("tool_arguments", parsed_arguments)
    .with_evidence("followup_consumed_result", serde_json::json!(true));
    if total_input != 0 || total_output != 0 {
        stage = stage.with_evidence("usage", usage_evidence(total_input, total_output, 0, 0));
    }
    Ok(stage)
}

/// Stage: reasoning capability (observe-only).
///
/// Delegates to the shared [`run_live_native_provider_reasoning_smoke`] so the
/// native Claude runtime records whether the model streamed reasoning text
/// (extended thinking) or hid it behind an opaque signal.
pub async fn run_live_claude_native_reasoning_smoke(
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let provider = build_native_claude_provider(model)?;
    run_live_native_provider_reasoning_smoke(&provider, model, "Claude").await
}
