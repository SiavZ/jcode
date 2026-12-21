// Purpose: Publish compatible and native smoke probes and register optional Gemini thought checks.
// Invariants: Keep credential-dependent thought tests ignored by default and expose production probes independently of test fixtures.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/live_provider_probes.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/antigravity.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/claude.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/compatible.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/direct_usage.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/native.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/standalone.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/stream.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/tests.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/tools.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes_tool_replay.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/live_provider_probes.rs
// ├── crates/jcode-provider-doctor/src/lib.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/antigravity.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// └── crates/jcode-provider-doctor/src/provider_e2e/generic.rs
//! Live OpenAI-compatible provider probes shared by the auth lifecycle driver
//! and the provider doctor. These are pure HTTP/JSON checks with no test-only
//! dependencies, so they compile into the shipping binary.
//!
//! The OpenAI-compatible probes hit `/v1/chat/completions` directly. The native
//! Claude probes ([`run_live_claude_native_*`]) instead drive the production
//! [`jcode_provider_anthropic_runtime::AnthropicProvider`] runtime end-to-end (auth, OAuth preflight, request
//! shaping, SSE translation, tool-name mapping), so `provider-doctor claude`
//! exercises the exact code path a real subscription session uses rather than a
//! re-implementation of the Messages API.

use crate::doctor_spend::{Call, Probe};
use jcode_base::provider::Provider;
use jcode_base::provider_catalog::{OpenAiCompatibleProfile, ResolvedOpenAiCompatibleProfile};

mod antigravity;
mod claude;
mod compatible;
mod direct_usage;
mod native;
mod standalone;
mod stream;
mod tools;
pub(crate) use antigravity::*;
pub(crate) use claude::*;
pub use compatible::*;
pub(crate) use native::*;
pub use standalone::*;
pub(crate) use tools::native_provider_tool_smoke;

#[cfg(test)]
mod tests;

#[path = "live_provider_probes_tool_replay.rs"]
mod tool_replay;

#[cfg(test)]
mod live_gemini_thought_tests {
    use super::*;
    use jcode_provider_gemini_runtime::GeminiProvider;

    #[tokio::test]
    #[ignore = "requires live Antigravity OAuth credentials and network access"]
    async fn live_antigravity_gemini_streams_thoughts() {
        let model = jcode_env::var("JCODE_LIVE_ANTIGRAVITY_MODEL")
            .unwrap_or_else(|_| "gemini-3-flash".to_string());
        let stage = run_live_antigravity_native_reasoning_smoke(&model)
            .await
            .expect("live Antigravity reasoning smoke should succeed");
        eprintln!(
            "Antigravity live reasoning evidence: {}",
            serde_json::to_string_pretty(&stage).unwrap()
        );
        let deltas = stage
            .evidence
            .get("thinking_delta_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let chars = stage
            .evidence
            .get("reasoning_text_chars")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        assert!(
            deltas > 0 && chars > 0,
            "expected streamed thought deltas from Antigravity {model}, got evidence: {:?}",
            stage.evidence
        );
    }

    #[tokio::test]
    #[ignore = "requires live Gemini OAuth credentials and network access"]
    async fn live_gemini_code_assist_streams_thoughts() {
        let provider = GeminiProvider::new();
        let model = jcode_env::var("JCODE_LIVE_GEMINI_MODEL")
            .unwrap_or_else(|_| "gemini-2.5-pro".to_string());
        provider
            .set_model(&model)
            .expect("select live Gemini model");
        let stage = run_live_native_provider_reasoning_smoke(&provider, &model, "Gemini")
            .await
            .expect("live Gemini reasoning smoke should succeed");
        eprintln!(
            "Gemini live reasoning evidence: {}",
            serde_json::to_string_pretty(&stage).unwrap()
        );
        let deltas = stage
            .evidence
            .get("thinking_delta_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let chars = stage
            .evidence
            .get("reasoning_text_chars")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        assert!(
            deltas > 0 && chars > 0,
            "expected streamed thought deltas from Gemini {model}, got evidence: {:?}",
            stage.evidence
        );
    }
}
