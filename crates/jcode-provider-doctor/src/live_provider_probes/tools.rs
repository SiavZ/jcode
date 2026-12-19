// Purpose: Exercise tool parsing, result continuation and multi-call and parallel replay on a pinned runtime.
// Invariants: Require the initial round trip and distinguish skipped replay phases from verified ones.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/tools.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/stream.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes_tool_replay.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/tools.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes.rs
// └── crates/jcode-provider-doctor/src/live_provider_probes/antigravity.rs
use super::stream::*;
use super::tool_replay::*;
use anyhow::{Context, ensure};
use jcode_base::message::ToolDefinition;
use jcode_base::message::{ContentBlock, Message, Role};
use jcode_base::provider::Provider;

/// Stage: tool-call parse + execution loop + result follow-up against an
/// arbitrary native provider.
///
/// Three phases:
///
/// 1. **Single round-trip (gating):** ask the model to call a tool (assert a
///    parseable tool_use), then feed a synthetic tool_result back (assert the
///    model consumes it). This mirrors the historical assertion so providers
///    that already passed keep passing.
/// 2. **Multi-call signature replay (best-effort):** chain a *second* tool call
///    and replay a history that now contains **two** assistant `tool_use`
///    blocks, each carrying its own provider-emitted `thought_signature`. The
///    Antigravity/Cloud Code backend validates every `functionCall` in the
///    replayed history (not just the latest), so a transcript that drops an
///    earlier signature is rejected with `400 ... "Function call is missing a
///    thought_signature ... position N"`. A single round-trip can never
///    reproduce that, so we exercise the multi-call shape here. If the model
///    declines the second tool call (common for providers that do not emit
///    signatures at all), the phase records `multi_tool_replay: "skipped"`
///    rather than failing, so it never turns a previously-green provider red
///    for a non-signature reason.
/// 3. **Parallel tool calls in one turn (best-effort):** ask the model to call
///    the tool TWICE in a single assistant message, then replay BOTH `tool_use`
///    blocks (each with its own `thought_signature`) inside one assistant turn
///    and answer both `tool_result`s, asserting the backend accepts a single
///    assistant message carrying two `functionCall` parts. Distinct from the
///    sequential loop in phase 2. Records `parallel_tool_calls: "verified"` when
///    the model emitted >=2 calls in one turn and the follow-up was accepted, or
///    `"skipped"` when the model only emitted one (best-effort, never a fail).
pub async fn run_live_native_provider_tool_smoke(
    provider: &dyn Provider,
    model: &str,
    label: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();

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
        provider,
        &first_turn,
        &tools,
        system,
        std::time::Duration::from_secs(120),
    )
    .await?;

    ensure!(
        !first.tool_calls.is_empty(),
        "native {label} tool smoke produced no tool call (stop_reason={:?}, text={:?})",
        first.stop_reason,
        jcode_base::util::truncate_str(first.text.trim(), 200)
    );
    let tool_call = first.tool_calls[0].clone();
    ensure!(
        tool_call.name == tool_name,
        "native {label} tool smoke called unexpected tool {:?} (expected {tool_name})",
        tool_call.name
    );
    let parsed_arguments = parse_tool_arguments(&tool_call.input_json);
    ensure!(
        parsed_arguments.is_object(),
        "native {label} tool smoke produced non-object tool arguments: {:?}",
        tool_call.input_json
    );

    // Phase 1 (gating): replay the assistant's tool_use (carrying any thought
    // signature the backend requires) and answer it with a synthetic
    // tool_result, then assert the model consumes the result.
    let mut history = first_turn.clone();
    history.push(assistant_tool_use(&tool_call, &parsed_arguments));
    history.push(tool_result_then_text(
        &tool_call.id,
        "TOOL_RESULT_TOKEN=42. Report this token back to confirm you read it.",
    ));

    let second = consume_native_stream(
        provider,
        &history,
        &tools,
        system,
        std::time::Duration::from_secs(120),
    )
    .await?;

    ensure!(
        second.saw_message_end,
        "native {label} tool follow-up ended without a message_end event"
    );
    ensure!(
        second.text.contains("42"),
        "native {label} tool follow-up did not reflect the tool result token: {:?}",
        jcode_base::util::truncate_str(second.text.trim(), 200)
    );

    // Phase 2 (best-effort): drive an agentic loop that requires reading TWO
    // files so the model emits a *sequence* of tool calls. Each call is replayed
    // (carrying its captured signature) and answered with a synthetic result, so
    // by the final turn the request we send carries two assistant `functionCall`
    // blocks. That multi-call history is the only shape that reproduces the
    // Antigravity/Cloud Code `400 ... "Function call is missing a
    // thought_signature ... position N"`: a backend that validates *every*
    // signature rejects the request here if an earlier one was dropped, so the
    // `consume_native_stream` below surfaces the regression. If the model never
    // makes a second tool call (common for providers that emit no signatures at
    // all), the phase records `multi_tool_replay: "skipped"` rather than failing.
    let mut total_input = first.input_tokens + second.input_tokens;
    let mut total_output = first.output_tokens + second.output_tokens;
    let mut multi_tool_replay = "skipped";
    let mut signatures_present: Vec<bool> = Vec::new();

    let mut convo = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "Read two files using the read tool, one tool call at a time: first read \
                   /tmp/auth_tool_probe.txt, then read /tmp/auth_tool_probe_2.txt. After both \
                   reads, reply with the single word DONE. Call the tool now; do not answer \
                   in text first."
                .to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let synthetic_results = [
        "Contents of /tmp/auth_tool_probe.txt: alpha.",
        "Contents of /tmp/auth_tool_probe_2.txt: bravo.",
    ];
    // Cap the loop so a model that keeps calling tools cannot run forever.
    const MAX_TOOL_ROUNDS: usize = 4;
    let mut tool_round = 0usize;

    loop {
        // Number of assistant function calls already in the history we are about
        // to replay. Once this reaches two, a successful response proves the
        // backend accepted a multi-`functionCall` transcript with every
        // signature intact.
        let prior_calls = convo
            .iter()
            .filter(|message| {
                matches!(message.role, Role::Assistant)
                    && message
                        .content
                        .iter()
                        .any(|block| matches!(block, ContentBlock::ToolUse { .. }))
            })
            .count();

        let turn = consume_native_stream(
            provider,
            &convo,
            &tools,
            system,
            std::time::Duration::from_secs(120),
        )
        .await
        .with_context(|| {
            format!(
                "native {label} multi-tool signature replay was rejected (replayed history \
                 carried {prior_calls} function call(s); a backend that validates every \
                 functionCall signature fails here when an earlier thought_signature is dropped)"
            )
        })?;
        total_input += turn.input_tokens;
        total_output += turn.output_tokens;
        if prior_calls >= 2 {
            multi_tool_replay = "verified";
        }

        let Some(call) = turn.tool_calls.first().cloned() else {
            // Model produced a final (text) answer; the loop is done.
            break;
        };
        signatures_present.push(call.thought_signature.is_some());
        let args = parse_tool_arguments(&call.input_json);
        convo.push(assistant_tool_use(&call, &args));
        let result = synthetic_results
            .get(tool_round)
            .copied()
            .unwrap_or("Contents: omega.");
        convo.push(tool_result_then_text(&call.id, result));

        tool_round += 1;
        if tool_round >= MAX_TOOL_ROUNDS {
            break;
        }
    }

    // Phase 3 (best-effort): ask the model to call the tool TWICE in a single
    // assistant turn (parallel/batch tool calls), then replay BOTH tool_use
    // blocks inside ONE assistant message (each carrying its own captured
    // thought_signature) and answer BOTH tool_results. A backend that accepts a
    // single assistant message containing two `functionCall` parts completes the
    // follow-up cleanly; one that rejects parallel calls surfaces here. If the
    // model only emits a single call (common: many models serialize tool use),
    // we record `parallel_tool_calls: "skipped"` rather than failing.
    let mut parallel_tool_calls = "skipped";
    let mut parallel_call_count = 0usize;
    let parallel_turn = consume_native_stream(
        provider,
        &[Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "In this single turn, make TWO read tool calls at once (in parallel, in \
                       one message): read /tmp/auth_tool_probe.txt AND read \
                       /tmp/auth_tool_probe_2.txt. Emit both tool calls now; do not answer in \
                       text and do not wait for the first result before making the second call."
                    .to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        }],
        &tools,
        system,
        std::time::Duration::from_secs(120),
    )
    .await?;
    total_input += parallel_turn.input_tokens;
    total_output += parallel_turn.output_tokens;

    if parallel_turn.tool_calls.len() >= 2 {
        parallel_call_count = parallel_turn.tool_calls.len();
        // Build ONE assistant message holding every tool_use block (each with
        // its own signature), then ONE user message holding every tool_result.
        let assistant = assistant_parallel_tool_uses(&parallel_turn.tool_calls);
        let results = parallel_tool_results(&parallel_turn.tool_calls);
        let convo = vec![
            Message {
                role: Role::User,
                content: vec![ContentBlock::Text {
                    text: "In this single turn, make TWO read tool calls at once (in parallel, \
                           in one message): read /tmp/auth_tool_probe.txt AND read \
                           /tmp/auth_tool_probe_2.txt."
                        .to_string(),
                    cache_control: None,
                }]
                .into(),
                timestamp: None,
                tool_duration_ms: None,
            },
            assistant,
            results,
        ];
        let parallel_followup = consume_native_stream(
            provider,
            &convo,
            &tools,
            system,
            std::time::Duration::from_secs(120),
        )
        .await
        .with_context(|| {
            format!(
                "native {label} parallel tool-call replay was rejected (one assistant message \
                 carried {parallel_call_count} functionCall parts; a backend that does not \
                 accept parallel tool calls in a single message fails here)"
            )
        })?;
        total_input += parallel_followup.input_tokens;
        total_output += parallel_followup.output_tokens;
        ensure!(
            parallel_followup.saw_message_end,
            "native {label} parallel tool-call follow-up ended without a message_end event ({})",
            parallel_followup.diagnostics()
        );
        parallel_tool_calls = "verified";
    }

    let mut stage = jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::TOOL_CALL_PARSE,
    )
    .with_duration_ms(started.elapsed().as_millis() as u64)
    .with_evidence("model", serde_json::json!(model))
    .with_evidence("tool_name", serde_json::json!(tool_call.name))
    .with_evidence("tool_arguments", parsed_arguments)
    .with_evidence(
        "thought_signature_present",
        serde_json::json!(tool_call.thought_signature.is_some()),
    )
    .with_evidence("multi_tool_replay", serde_json::json!(multi_tool_replay))
    .with_evidence("multi_tool_call_count", serde_json::json!(tool_round))
    .with_evidence(
        "tool_call_signatures_present",
        serde_json::json!(signatures_present),
    )
    .with_evidence(
        "parallel_tool_calls",
        serde_json::json!(parallel_tool_calls),
    )
    .with_evidence(
        "parallel_tool_call_count",
        serde_json::json!(parallel_call_count),
    )
    .with_evidence("followup_consumed_result", serde_json::json!(true));
    if total_input != 0 || total_output != 0 {
        stage = stage.with_evidence("usage", usage_evidence(total_input, total_output, 0, 0));
    }
    Ok(stage)
}
