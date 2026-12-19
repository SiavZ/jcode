// Purpose: Drive a model-pinned Antigravity runtime for chat, streaming, tool replay and reasoning observations.
// Invariants: Require coherent completed output and use the shared signature replay probe for tool turns.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/antigravity.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/native.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/stream.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/tools.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/antigravity.rs
// └── crates/jcode-provider-doctor/src/live_provider_probes.rs
use super::native::run_live_native_provider_reasoning_smoke;
use super::stream::*;
use super::tools::run_live_native_provider_tool_smoke;
use anyhow::{Context, ensure};
use jcode_base::message::{ContentBlock, Message, Role};
use jcode_base::provider::Provider;
use jcode_provider_antigravity_runtime::AntigravityProvider;

// === Native Antigravity probes ============================================
//
// Antigravity is a Google OAuth login provider whose `generateContent` runtime
// multiplexes Gemini, Claude, and gpt-oss upstreams behind one Cloud Code
// endpoint. Like the native Claude probes, these drive the production
// [`AntigravityProvider`] runtime end-to-end (OAuth token load/refresh, project
// resolution, request shaping, the Gemini->StreamEvent translation, the
// per-model schema normalization, and Gemini-3 thought-signature replay) so
// `provider-doctor antigravity` exercises the exact path a real session uses.

/// Build a fresh native Antigravity provider pinned to `model`.
fn build_native_antigravity_provider(model: &str) -> anyhow::Result<AntigravityProvider> {
    let provider = AntigravityProvider::new();
    provider
        .set_model(model)
        .with_context(|| format!("select Antigravity model `{model}` for native probe"))?;
    Ok(provider)
}

/// Stage: non-streaming chat completion (a single coherent final answer).
pub async fn run_live_antigravity_native_smoke(
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    let provider = build_native_antigravity_provider(model)?;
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
        std::time::Duration::from_secs(90),
    )
    .await?;

    ensure!(
        outcome.saw_message_end,
        "native Antigravity smoke ended without a message_end event ({})",
        outcome.diagnostics()
    );
    ensure!(
        outcome.text.contains("AUTH_TEST_OK"),
        "native Antigravity smoke returned unexpected content: {:?} ({})",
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
/// The Antigravity runtime streams SSE responses from `streamGenerateContent`
/// and emits live thinking/text deltas as chunks arrive.
pub async fn run_live_antigravity_native_stream_smoke(
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    let provider = build_native_antigravity_provider(model)?;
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
            &provider,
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
        "native Antigravity stream smoke ended without a message_end event ({})",
        outcome.diagnostics()
    );
    ensure!(
        outcome.chunk_count > 0,
        "native Antigravity stream smoke produced no streamed text deltas after {attempts} attempt(s) ({}); last: {}",
        outcome.diagnostics(),
        last_err.as_deref().unwrap_or("n/a")
    );
    ensure!(
        outcome.text.contains("STREAM_TEST_OK"),
        "native Antigravity stream smoke returned unexpected content: {:?} ({})",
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

/// Stage: tool-call parse + execution loop + result follow-up.
///
/// Delegates to the shared native tool smoke ([`run_live_native_provider_tool_smoke`])
/// so Antigravity exercises the same two phases as every other native runtime:
/// a single round-trip plus a **multi-call signature replay** that rebuilds a
/// history of two assistant `tool_use` blocks. Gemini-3 attaches a
/// `thought_signature` to each function call that the Cloud Code backend
/// requires replayed on later turns; the multi-call phase is what actually
/// reproduces the `400 ... "Function call is missing a thought_signature ...
/// position N"` field failure (a single round-trip cannot). Evidence for the
/// `tool_call_parse`, `tool_execution_loop`, `tool_result_followup`, and
/// `real_jcode_tool_smoke` checkpoints.
pub async fn run_live_antigravity_native_tool_smoke(
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let provider = build_native_antigravity_provider(model)?;
    run_live_native_provider_tool_smoke(&provider, model, "Antigravity").await
}

/// Stage: reasoning capability (observe-only).
///
/// Delegates to the shared [`run_live_native_provider_reasoning_smoke`] so
/// Antigravity records whether the resolved model streams reasoning thought
/// summaries (`ThinkingDelta`) or hides reasoning behind an opaque signal.
pub async fn run_live_antigravity_native_reasoning_smoke(
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let provider = build_native_antigravity_provider(model)?;
    run_live_native_provider_reasoning_smoke(&provider, model, "Antigravity").await
}
