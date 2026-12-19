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

/// Provider-reported usage for a non-agent completion.
///
/// Streams may report usage more than once (for example a start event with
/// input tokens and a final event with output tokens). Each field keeps the
/// latest value reported, matching how the agent turn loop treats repeated
/// `TokenUsage` events (they are cumulative snapshots, not deltas).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimpleCompletionUsage {
    /// Model requested before the call, including private routing aliases.
    pub requested_model: Option<String>,
    /// Actual model explicitly reported by this response, never inferred.
    pub resolved_model: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
}

/// Normalize optional response metadata without falling back to a configured ID.
pub fn nonempty_response_model(model: Option<&str>) -> Option<&str> {
    model.map(str::trim).filter(|model| !model.is_empty())
}

impl SimpleCompletionUsage {
    pub fn observe(
        &mut self,
        input: Option<u64>,
        output: Option<u64>,
        cache_read: Option<u64>,
        cache_creation: Option<u64>,
    ) {
        if input.is_some() {
            self.input_tokens = input;
        }
        if output.is_some() {
            self.output_tokens = output;
        }
        if cache_read.is_some() {
            self.cache_read_input_tokens = cache_read;
        }
        if cache_creation.is_some() {
            self.cache_creation_input_tokens = cache_creation;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none()
            && self.output_tokens.is_none()
            && self.cache_read_input_tokens.is_none()
            && self.cache_creation_input_tokens.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct NativeCompactionResult {
    pub summary_text: Option<String>,
    pub openai_encrypted_content: Option<String>,
    /// Provider counters for this separately billed compaction request.
    pub usage: Option<SimpleCompletionUsage>,
}
