// Purpose: Retain partial usage, model attribution and error causes for simple completion and native compaction results.
// Invariants: Only supplied counters replace prior observations. Blank model IDs stay absent and refusal or safety stops remain identifiable.
// Outbound module/file tree:
// crates/jcode-provider-core/src/simple_completion.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/simple_completion.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_tests.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// └── crates/jcode-tui/src/tui/app/turn/events.rs
use crate::SimpleCompletionUsage;

/// True when a provider stop reason is a model-side refusal, safety, or
/// content-filter stop rather than a normal end of turn or truncation.
pub fn is_guardrail_stop_reason(stop_reason: Option<&str>) -> bool {
    let Some(reason) = stop_reason else {
        return false;
    };
    let reason = reason.trim().to_ascii_lowercase();
    matches!(reason.as_str(), "refusal" | "content_filter" | "safety")
        || reason.contains("guardrail")
        || reason.contains("policy_violation")
}

/// Failed simple completion with the usage already observed before failure.
/// Dropping the completion future (for example on timeout) cannot return this
/// snapshot. Cancellation accounting requires a separate observer lifecycle.
#[derive(Debug)]
pub struct SimpleCompletionError {
    pub usage: SimpleCompletionUsage,
    /// Request API transport, retained for correct usage/cache normalization.
    /// This is not the upstream compute vendor returned by a gateway.
    pub provider: String,
    pub model: String,
    pub(super) source: anyhow::Error,
}

impl SimpleCompletionError {
    pub fn new(
        source: anyhow::Error,
        usage: SimpleCompletionUsage,
        provider: String,
        model: String,
    ) -> Self {
        Self {
            usage,
            provider,
            model,
            source,
        }
    }
}

impl std::fmt::Display for SimpleCompletionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, f)
    }
}

impl std::error::Error for SimpleCompletionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

#[derive(Debug, Clone)]
pub struct NativeCompactionResult {
    pub summary_text: Option<String>,
    pub openai_encrypted_content: Option<String>,
    /// Provider counters for this separately billed compaction request.
    pub usage: Option<SimpleCompletionUsage>,
}
