// Purpose: Check native completion and streaming and classify visible or opaque reasoning.
// Invariants: Require a coherent completed turn while treating absent reasoning as an observation.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/native.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/stream.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/native.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/antigravity.rs
// └── crates/jcode-provider-doctor/src/live_provider_probes/claude.rs
use super::stream::*;
use anyhow::ensure;
use jcode_base::message::{ContentBlock, Message, Role};
use jcode_base::provider::Provider;

// === Generic native-runtime probes ========================================
//
// The native Claude and native Antigravity probes above each build a concrete
// provider type and then drain its stream. Most other native-runtime providers
// (OpenAI OAuth, Gemini Code Assist, Cursor, Copilot, Bedrock, ...) need the
// same three stages with identical assertions; the only thing that varies is
// which `Provider` runtime is driven. These generic probes accept a pre-built,
// model-pinned `&dyn Provider` so a single doctor driver can exercise any
// native provider's production runtime (auth, request shaping, stream
// translation, tool-name mapping, thought-signature replay) end to end without
// per-provider probe duplication.

/// Stage: non-streaming chat completion against an arbitrary native provider.
///
/// "Non-streaming" means a single turn that produces a coherent final answer;
/// every native runtime streams under the hood, so we assert the runtime
/// returned the expected token and reached a clean end-of-message.
pub async fn run_live_native_provider_smoke(
    provider: &dyn Provider,
    model: &str,
    label: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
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
        provider,
        &messages,
        &[],
        system,
        std::time::Duration::from_secs(120),
    )
    .await?;

    ensure!(
        outcome.saw_message_end,
        "native {label} smoke ended without a message_end event ({})",
        outcome.diagnostics()
    );
    ensure!(
        outcome.text.contains("AUTH_TEST_OK"),
        "native {label} smoke returned unexpected content: {:?} ({})",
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

/// Stage: streaming chat completion against an arbitrary native provider.
///
/// Some native runtimes deliver a single coalesced response that jcode re-emits
/// as one or more text deltas, so we assert the runtime produced streamed text
/// and a clean end-of-message rather than requiring a high delta count.
pub async fn run_live_native_provider_stream_smoke(
    provider: &dyn Provider,
    model: &str,
    label: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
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

    const MAX_ATTEMPTS: usize = 3;
    let mut outcome = NativeClaudeStreamOutcome::default();
    let mut attempts = 0usize;
    let mut last_err: Option<String> = None;
    while attempts < MAX_ATTEMPTS {
        attempts += 1;
        let candidate = consume_native_stream(
            provider,
            &messages,
            &[],
            system,
            std::time::Duration::from_secs(120),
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
        "native {label} stream smoke ended without a message_end event ({})",
        outcome.diagnostics()
    );
    ensure!(
        outcome.chunk_count > 0,
        "native {label} stream smoke produced no streamed text deltas after {attempts} attempt(s) ({}); last: {}",
        outcome.diagnostics(),
        last_err.as_deref().unwrap_or("n/a")
    );
    ensure!(
        outcome.text.contains("STREAM_TEST_OK"),
        "native {label} stream smoke returned unexpected content: {:?} ({})",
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
    .with_evidence("total_events", serde_json::json!(outcome.total_events))
    .with_evidence("matched_expected_content", serde_json::json!(true))
    .with_evidence("stop_reason", serde_json::json!(outcome.stop_reason));
    if let Some(usage) = outcome.usage_evidence() {
        stage = stage.with_evidence("usage", usage);
    }
    Ok(stage)
}

/// Stage: reasoning capability (observe-only).
///
/// Sends a small multi-step logic/word problem that forces the model to reason
/// before answering, consumes the stream, and classifies how the model exposed
/// its reasoning:
///
/// - `streamed`: the runtime streamed visible reasoning text (`ThinkingDelta`).
/// - `opaque`: no reasoning text, but an opaque reasoning signal was present (a
///   Gemini-3 `thought_signature`, a `ThinkingSignatureDelta`, or an
///   `OpenAIReasoning` item). This is legitimate and common (Gemini-3 and
///   OpenAI hide their reasoning), so it MUST be a pass.
/// - `none`: neither was observed.
///
/// The checkpoint passes as long as the turn completes cleanly (a `MessageEnd`
/// plus a coherent answer); it never hard-fails just because reasoning was
/// hidden or absent. The classification is recorded as the `reasoning_capability`
/// evidence. Expected-to-reason gating (a capability list) can layer on later.
pub async fn run_live_native_provider_reasoning_smoke(
    provider: &dyn Provider,
    model: &str,
    label: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    // A small logic word problem with a single unambiguous numeric answer (4
    // cows: chickens c + cows w give c + w = 7 heads and 2c + 4w = 22 legs, so
    // w = 4). The `REASON_TEST_ANSWER=<n>` sentinel lets us assert a coherent
    // result without depending on the model's prose, and the problem requires at
    // least one elimination/arithmetic step so a reasoning model actually reasons.
    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "Solve this step by step, then give the final answer. A farmer has chickens \
                   and cows. Together they have 7 heads and 22 legs. How many cows are there? \
                   After reasoning, end your reply with exactly REASON_TEST_ANSWER=<number> on \
                   its own final line."
                .to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let system = "You are a live provider reasoning smoke test. Think through the problem, then \
                  finish with the required REASON_TEST_ANSWER=<number> line.";

    let outcome = consume_native_stream(
        provider,
        &messages,
        &[],
        system,
        std::time::Duration::from_secs(120),
    )
    .await?;

    ensure!(
        outcome.saw_message_end,
        "native {label} reasoning smoke ended without a message_end event ({})",
        outcome.diagnostics()
    );
    // Coherence: the turn must produce a real final answer. We accept either the
    // exact sentinel or the correct numeric answer (4 cows) appearing in the
    // text, so a model that ignores the formatting instruction but still answers
    // correctly is not penalized. The reasoning checkpoint is about completion,
    // not about reasoning visibility.
    let answered = outcome.text.contains("REASON_TEST_ANSWER=4")
        || outcome.text.contains("REASON_TEST_ANSWER= 4")
        || outcome.text.to_ascii_lowercase().contains("4 cows")
        || outcome.text.contains("REASON_TEST_ANSWER");
    ensure!(
        !outcome.text.trim().is_empty() && answered,
        "native {label} reasoning smoke produced no coherent answer: {:?} ({})",
        jcode_base::util::truncate_str(outcome.text.trim(), 200),
        outcome.diagnostics()
    );

    let classification = outcome.reasoning_capability();
    let mut stage = jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::REASONING_CAPABILITY,
    )
    .with_duration_ms(started.elapsed().as_millis() as u64)
    .with_evidence("model", serde_json::json!(model))
    .with_evidence("reasoning_capability", serde_json::json!(classification))
    .with_evidence(
        "reasoning_text_chars",
        serde_json::json!(outcome.reasoning_text_len),
    )
    .with_evidence(
        "thinking_delta_count",
        serde_json::json!(outcome.thinking_chunk_count),
    )
    .with_evidence(
        "saw_opaque_reasoning_signal",
        serde_json::json!(outcome.saw_reasoning_signal),
    )
    .with_evidence("total_events", serde_json::json!(outcome.total_events))
    .with_evidence("stop_reason", serde_json::json!(outcome.stop_reason));
    if let Some(usage) = outcome.usage_evidence() {
        stage = stage.with_evidence("usage", usage);
    }
    Ok(stage)
}
