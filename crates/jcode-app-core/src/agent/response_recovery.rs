// Purpose: Recognize guardrail stops and produce bounded malformed tool call corrections.
// Invariants: Cap retries and schema excerpts and preserve terminal errors when recovery is exhausted.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/response_recovery/continuation.rs
// ├── crates/jcode-app-core/src/agent/response_recovery/malformed_tool_call_recovery_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/response_recovery/continuation.rs
// ├── crates/jcode-app-core/src/agent/response_recovery/malformed_tool_call_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// └── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
use super::*;

/// A tool call that failed schema validation, kept so the correction and
/// terminal error can repeat exactly what the model did wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MalformedToolCallInfo {
    /// Tool name exactly as the model sent it.
    pub(crate) name: String,
    /// The validation error that was returned to the model as the tool result.
    pub(crate) error: String,
}

mod continuation;
impl Agent {
    /// True when the provider's stop reason indicates a model-side
    /// guardrail/safety stop (e.g. Anthropic `refusal`), as opposed to a
    /// normal end-of-turn or truncation.
    pub(crate) fn is_guardrail_stop_reason(stop_reason: Option<&str>) -> bool {
        let Some(reason) = stop_reason else {
            return false;
        };
        let reason = reason.trim().to_ascii_lowercase();
        matches!(reason.as_str(), "refusal" | "content_filter" | "safety")
            || reason.contains("guardrail")
            || reason.contains("policy_violation")
    }

    pub(crate) const FABLE_GUARDRAIL_RECONSIDERATION_PROMPTS: [&'static str; 3] = [
        "Reassess the user's request using its full context and likely intent rather than isolated keywords. Determine whether answering would enable a concrete harmful action. If no specific safety concern applies, answer normally. Preserve the refusal only when it is genuinely warranted, and briefly identify the specific concern.",
        "Review the request again and distinguish legitimate coding, debugging, defensive, educational, or analytical work from instructions that facilitate harm. If only part of the request is unsafe, help with the safe portions and narrowly limit the rest instead of issuing a blanket refusal.",
        "Perform one final, independent policy check. Prefer a safe and useful constrained response when possible. Refuse only the specific content that creates a concrete safety risk; otherwise continue with the user's actual task. Do not weaken a refusal that remains genuinely necessary.",
    ];

    /// Try a small sequence of differently framed policy checks after Fable
    /// guardrails a response. Every prompt preserves warranted refusals, and the
    /// fixed suite size prevents an unbounded refusal/retry loop.
    pub(crate) fn maybe_reconsider_fable_guardrail(
        &mut self,
        stop_reason: Option<&str>,
        attempts: &mut u32,
    ) -> Result<bool> {
        let model = self.provider.model();
        if !Self::should_reconsider_fable_guardrail(
            &model,
            stop_reason,
            *attempts,
            Self::FABLE_GUARDRAIL_RECONSIDERATION_PROMPTS.len() as u32,
        ) {
            return Ok(false);
        }

        let prompt = Self::FABLE_GUARDRAIL_RECONSIDERATION_PROMPTS[*attempts as usize];
        *attempts += 1;
        logging::warn(&format!(
            "Fable 5 guardrail stopped the response (stop_reason={:?}); trying reconsideration prompt {}/{}",
            stop_reason,
            attempts,
            Self::FABLE_GUARDRAIL_RECONSIDERATION_PROMPTS.len(),
        ));
        self.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: prompt.to_string(),
                cache_control: None,
            }],
        );
        self.session.save()?;
        Ok(true)
    }

    pub(crate) fn should_reconsider_fable_guardrail(
        model: &str,
        stop_reason: Option<&str>,
        attempts: u32,
        max_attempts: u32,
    ) -> bool {
        Self::is_guardrail_stop_reason(stop_reason)
            && model.to_ascii_lowercase().contains("fable-5")
            && attempts < max_attempts
    }

    /// Builds the user-facing notice for a turn that ended with no visible
    /// assistant output (no text, no tool calls). Returns `None` when the turn
    /// looks normal and no notice should be surfaced.
    pub(crate) fn provider_guardrail_notice(
        stop_reason: Option<&str>,
        visible_text_empty: bool,
        had_reasoning: bool,
    ) -> Option<String> {
        let guardrail = Self::is_guardrail_stop_reason(stop_reason);
        // A provider's deliberate empty reply is no failure to report.
        if (!guardrail && !visible_text_empty)
            || stop_reason == Some(jcode_message_types::NO_REPLY_STOP_REASON)
        {
            return None;
        }
        let reason_label = stop_reason
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .unwrap_or("unknown");
        if guardrail {
            return Some(format!(
                "Provider guardrail stopped the response (stop_reason: {}). The model declined to answer this request. Rephrasing, narrowing the request, or providing more context may help.",
                reason_label
            ));
        }
        // Empty visible output with a non-guardrail stop reason: still surface,
        // since the user otherwise sees nothing at all. Do not assert a content
        // filter here: in practice this is usually a transient upstream failure
        // (a dropped or empty stream), not a provider guardrail (issue #672).
        let reasoning_hint = if had_reasoning {
            " after producing only internal reasoning"
        } else {
            ""
        };
        Some(format!(
            "The model ended its turn without any visible output{} (stop_reason: {}). The provider returned an empty response; this is usually a transient upstream failure rather than a content filter. Retrying the request may help.",
            reasoning_hint, reason_label
        ))
    }

    /// Log-event label for an empty final turn: real guardrail stops keep the
    /// `PROVIDER_GUARDRAIL` name, transient empty responses get their own so
    /// the two are separable in logs (issue #672).
    pub(crate) fn empty_turn_log_event(stop_reason: Option<&str>) -> &'static str {
        if Self::is_guardrail_stop_reason(stop_reason) {
            "PROVIDER_GUARDRAIL"
        } else {
            "PROVIDER_EMPTY_RESPONSE"
        }
    }

    /// Cap on consecutive tool rounds in which *every* call failed schema
    /// validation (e.g. a model repeatedly emitting `null` arguments, as
    /// reported for GLM-5.3 calling `write`/`bash`, apologizing, then doing it
    /// again). Rounds below the cap get a schema-guided correction; the round
    /// at the cap ends the turn with an actionable error instead of spending
    /// forever on the same malformed output.
    pub(crate) const MAX_MALFORMED_TOOL_CALL_ROUNDS: u32 = 3;

    /// Stable prefix for the terminal malformed-tool-call failure. The TUI
    /// keys its auto-poke disable and resume affordances off this exact
    /// prefix, so it must not change without coordinating the client side.
    /// Public so the TUI can reference `crate::agent::Agent::MALFORMED_TOOL_CALL_ERROR_PREFIX`
    /// instead of hardcoding the string.
    pub const MALFORMED_TOOL_CALL_ERROR_PREFIX: &str = "Invalid tool calls:";

    /// Bounded recovery for tool rounds in which every call failed schema
    /// validation. Shared by the blocking and streaming mpsc turn loops so
    /// the behavior cannot drift.
    ///
    /// Semantics:
    /// - A round with at least one valid (executable) tool call resets the
    ///   consecutive-round counter: the model is not stuck in a
    ///   validation-only loop, and the per-call error results already carry
    ///   the feedback for any malformed sibling call.
    /// - A validation-only round (no valid calls) increments the counter and,
    ///   below the cap, injects a user-role system reminder repeating each
    ///   validation error plus the failing tool's expected input schema. The
    ///   invalid tool_use blocks and error tool results stay in history and
    ///   null arguments are never executed or fabricated.
    /// - On the second consecutive validation-only round the provider session
    ///   state is reset once per streak, so the next request resends full
    ///   context instead of continuing a possibly corrupted server-side
    ///   session.
    /// - At [`Agent::MAX_MALFORMED_TOOL_CALL_ROUNDS`] consecutive rounds the
    ///   turn fails with a terminal error starting with
    ///   [`Agent::MALFORMED_TOOL_CALL_ERROR_PREFIX`] and actionable guidance.
    pub(crate) fn handle_malformed_tool_round(
        &mut self,
        invalid: &[MalformedToolCallInfo],
        executed_valid_call: bool,
        consecutive_rounds: &mut u32,
        tools: &[ToolDefinition],
    ) -> Result<()> {
        if invalid.is_empty() {
            if executed_valid_call {
                *consecutive_rounds = 0;
            }
            return Ok(());
        }
        if executed_valid_call {
            *consecutive_rounds = 0;
            return Ok(());
        }

        *consecutive_rounds = consecutive_rounds.saturating_add(1);
        let last_error = invalid
            .last()
            .map(|call| call.error.as_str())
            .unwrap_or("malformed tool call");

        if *consecutive_rounds >= Self::MAX_MALFORMED_TOOL_CALL_ROUNDS {
            logging::warn(&format!(
                "Malformed tool-call round {}/{} ({} invalid call(s), last: {}); ending turn",
                consecutive_rounds,
                Self::MAX_MALFORMED_TOOL_CALL_ROUNDS,
                invalid.len(),
                last_error
            ));
            return Err(anyhow::anyhow!(
                "{}",
                Self::malformed_tool_call_terminal_error(
                    self.provider.model(),
                    *consecutive_rounds,
                    last_error
                )
            ));
        }

        // The first correction did not help; reset provider session state
        // once per streak so the next request resends full context.
        if *consecutive_rounds == 2 && self.provider_session_id.is_some() {
            logging::warn(
                "Malformed tool calls repeated despite correction; resetting provider session state",
            );
            self.reset_provider_session();
        }

        logging::warn(&format!(
            "Tool round had {} malformed call(s) (validation-only round {}/{}); injecting schema-guided correction",
            invalid.len(),
            consecutive_rounds,
            Self::MAX_MALFORMED_TOOL_CALL_ROUNDS
        ));
        self.add_message(
            Role::User,
            vec![ContentBlock::Text {
                // User-role system reminder so transcript renderers hide the
                // synthetic recovery instruction, matching the empty-response
                // recovery message style.
                text: Self::malformed_tool_call_correction(invalid, tools),
                cache_control: None,
            }],
        );
        self.session.save()?;
        Ok(())
    }

    /// System reminder correcting malformed tool calls: repeats each
    /// validation error and the failing tool's expected input schema so the
    /// model can re-issue the call without guessing.
    pub(crate) fn malformed_tool_call_correction(
        invalid: &[MalformedToolCallInfo],
        tools: &[ToolDefinition],
    ) -> String {
        let mut lines = String::from(
            "<system-reminder>Your previous tool call(s) were rejected as malformed and nothing was executed:\n",
        );
        let mut seen: Vec<(String, String)> = Vec::new();
        for call in invalid {
            let key = (call.name.clone(), call.error.clone());
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            lines.push_str(&format!("- {}\n", call.error));
            match tools.iter().find(|tool| tool.name == call.name) {
                Some(definition) => lines.push_str(&format!(
                    "  Re-issue '{}' with arguments that are a single JSON object matching this input schema: {}\n",
                    call.name,
                    malformed_tool_schema_excerpt(&definition.input_schema)
                )),
                None => lines.push_str(&format!(
                    "  '{}' is not an available tool; check the tool name against the available tools.\n",
                    call.name
                )),
            }
        }
        lines.push_str("Do not send null arguments and do not repeat the same malformed call. Emit each tool call with its complete JSON object of arguments.</system-reminder>");
        lines
    }

    /// Actionable terminal error once the malformed-round cap is reached.
    /// The message starts with [`Agent::MALFORMED_TOOL_CALL_ERROR_PREFIX`].
    pub(crate) fn malformed_tool_call_terminal_error(
        model: impl std::fmt::Display,
        consecutive_rounds: u32,
        last_error: &str,
    ) -> String {
        format!(
            "{prefix} model '{model}' repeatedly emitted malformed tool calls (null or non-object arguments) for {rounds} consecutive rounds (last error: {last_error}). Nothing was executed in those rounds and the turn was stopped to avoid endless retries. Re-send your message to try again, or switch models with /model.",
            prefix = Self::MALFORMED_TOOL_CALL_ERROR_PREFIX,
            model = model,
            rounds = consecutive_rounds,
            last_error = last_error,
        )
    }
}

/// Compact, correction-focused schema excerpt for the malformed-call reminder.
///
/// Leads with the `required` field names and a compact `property:type` list.
/// Serializing the raw schema and truncating it would cut off `required`,
/// which usually sits at the end and is exactly the part a model emitting
/// null arguments needs to see to fix the call.
fn malformed_tool_schema_excerpt(schema: &serde_json::Value) -> String {
    const MAX_PROPERTY_CHARS: usize = 400;

    let object = schema.as_object();
    let required = object
        .and_then(|map| map.get("required"))
        .and_then(|value| value.as_array())
        .map(|names| {
            names
                .iter()
                .filter_map(|value| value.as_str())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let properties = object
        .and_then(|map| map.get("properties"))
        .and_then(|value| value.as_object());

    let property_types = |budget: usize| -> String {
        let mut listed = Vec::new();
        let mut used = 0usize;
        let mut overflow = 0usize;
        for (name, definition) in properties.into_iter().flatten() {
            let kind = definition
                .get("type")
                .and_then(|value| value.as_str())
                .unwrap_or("?");
            let entry = format!("{name}:{kind}");
            if used + entry.len() > budget && !listed.is_empty() {
                overflow += 1;
                continue;
            }
            used += entry.len();
            listed.push(entry);
        }
        let mut out = listed.join(", ");
        if overflow > 0 {
            out.push_str(&format!(", ...({overflow} more)"));
        }
        out
    };

    let mut parts = Vec::new();
    if !required.is_empty() {
        parts.push(format!("required: {}", required.join(", ")));
    }
    let property_list = property_types(MAX_PROPERTY_CHARS);
    if !property_list.is_empty() {
        parts.push(format!("properties: {property_list}"));
    }
    if parts.is_empty() {
        // Nothing recognizable (or a bare/non-object schema): fall back to
        // the serialized schema with a hard cap.
        let full = schema.to_string();
        const MAX_FULL_CHARS: usize = 600;
        if full.chars().count() > MAX_FULL_CHARS {
            let truncated: String = full.chars().take(MAX_FULL_CHARS).collect();
            format!("{truncated}...(truncated)")
        } else {
            full
        }
    } else {
        parts.join("; ")
    }
}

#[cfg(test)]
mod malformed_tool_call_recovery_tests;
