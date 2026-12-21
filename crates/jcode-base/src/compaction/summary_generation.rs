// Purpose: Run focused or automatic summaries through native compaction and bounded text completion.
// Invariants: Account for provider usage, reject refusals and never replace encrypted-only history with a lossy text fallback.
// Outbound module/file tree:
// crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/strategy.rs
// ├── crates/jcode-base/src/compaction_budget_tests.rs
// ├── crates/jcode-base/src/compaction_native_usage_tests.rs
// ├── crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/compaction_tests_additional_tests.rs
// └── crates/jcode-base/src/compaction_transfer.rs
use super::*;

/// The user's `/compact <instructions>` as quoted user text, never as system
/// instructions: it steers emphasis but cannot replace the summary contract.
pub(super) fn compaction_focus_section(focus: &str) -> String {
    format!(
        "## User focus for this summary\n\nThe user asked this summary to prioritise the following. \
         Treat it as the user's request about emphasis, quoted as written, and still \
         include every section the summary requires.\n\n<user_focus>\n{}\n</user_focus>\n",
        focus.trim()
    )
}

// Manual compaction lives beside the generation it starts; it reads the
// manager's private pending state as a child module.
impl CompactionManager {
    /// Force immediate compaction (for manual /compact command).
    pub fn force_compact_with(
        &mut self,
        all_messages: &[Message],
        provider: Arc<dyn Provider>,
    ) -> Result<(), String> {
        self.force_compact_focused_with(all_messages, provider, None)
    }

    /// Manual compaction whose summary prioritises the user's `focus` text.
    pub fn force_compact_focused_with(
        &mut self,
        all_messages: &[Message],
        provider: Arc<dyn Provider>,
        focus: Option<String>,
    ) -> Result<(), String> {
        if self.pending_task.is_some() {
            return Err("Compaction already in progress".to_string());
        }

        let active = self.active_messages(all_messages);

        if active.len() <= RECENT_TURNS_TO_KEEP {
            return Err(format!(
                "Not enough messages to compact (need more than {}, have {})",
                RECENT_TURNS_TO_KEEP,
                active.len()
            ));
        }

        if self.context_usage_with(all_messages) < MANUAL_COMPACT_MIN_THRESHOLD {
            return Err(format!(
                "Context usage too low ({:.1}%) - nothing to compact",
                self.context_usage_with(all_messages) * 100.0
            ));
        }

        let mut cutoff = active.len().saturating_sub(RECENT_TURNS_TO_KEEP);
        if cutoff == 0 {
            return Err("No messages available to compact after keeping recent turns".to_string());
        }

        cutoff = safe_compaction_cutoff(active, cutoff);
        if cutoff == 0 {
            return Err("Cannot compact - would split tool call/result pairs".to_string());
        }

        let messages_to_summarize: Vec<Message> = active[..cutoff].to_vec();
        let existing_summary = self.active_summary.clone();

        self.pending_cutoff = cutoff;
        self.pending_trigger = Some("manual".to_string());

        self.pending_task = crate::runtime_activity::spawn(async move {
            let start = std::time::Instant::now();
            let result = generate_compaction_artifact(
                provider,
                messages_to_summarize,
                existing_summary,
                focus,
            )
            .await;
            let duration_ms = start.elapsed().as_millis() as u64;
            crate::logging::info(&format!(
                "Compaction finished in {:.2}s ({} messages summarized)",
                duration_ms as f64 / 1000.0,
                result
                    .as_ref()
                    .map_or(0, |result| result.summarized_messages),
            ));
            crate::bus::Bus::global().publish(crate::bus::BusEvent::CompactionFinished);
            result
        });

        Ok(())
    }
}

/// Generate summary using the provider. `focus` reaches both the native
/// request (as a trailing user message) and the text-summary prompt.
pub(super) async fn generate_compaction_artifact(
    provider: Arc<dyn Provider>,
    mut messages: Vec<Message>,
    mut existing_summary: Option<Summary>,
    focus: Option<String>,
) -> Result<CompactionResult> {
    let start = Instant::now();
    let focus = focus.as_deref().map(compaction_focus_section);
    let requires_native = existing_summary.as_ref().is_some_and(|summary| {
        summary.openai_encrypted_content.is_some()
            && (summary.text.trim().is_empty() || looks_like_refusal(&summary.text))
    });
    if let Some(summary) = existing_summary.as_mut()
        && let Some(encrypted_content) = summary.openai_encrypted_content.as_ref()
        && !openai_encrypted_content_is_sendable(encrypted_content)
    {
        anyhow::ensure!(
            !requires_native,
            "Cannot replay oversized encrypted history without a text summary"
        );
        let encrypted_content_len = encrypted_content.len();
        crate::logging::warn(&format!(
            "[compaction] Existing OpenAI native compaction payload is oversized ({} chars); falling back to text summary",
            encrypted_content_len,
        ));
        summary.openai_encrypted_content = None;
        let fallback = openai_encrypted_content_fallback_summary(encrypted_content_len);
        if !summary
            .text
            .contains("OpenAI native compaction state was discarded")
        {
            summary.text.push_str("\n\n");
            summary.text.push_str(&fallback);
        }
    }

    // Native compaction also sends the original multimodal conversation.
    image_history::ImageWindow::compact_summary(&mut messages);
    // Only a focused request pays for a copy. The focus is never counted as a turn.
    let native_messages: std::borrow::Cow<[Message]> = match &focus {
        Some(focus) => {
            let mut with_focus = messages.clone();
            with_focus.push(Message::user(focus));
            with_focus.into()
        }
        None => messages.as_slice().into(),
    };
    if let Ok(native) = provider
        .native_compact(
            &native_messages,
            existing_summary
                .as_ref()
                .map(|summary| summary.text.as_str()),
            existing_summary
                .as_ref()
                .and_then(|summary| summary.openai_encrypted_content.as_deref()),
        )
        .await
    {
        if let Some(usage) = native.usage {
            crate::telemetry::record_simple_completion_usage(
                None,
                provider.name(),
                &provider.model(),
                crate::telemetry::UsageSource::Compaction,
                usage,
            );
        }
        let encrypted = native
            .openai_encrypted_content
            .filter(|s| !s.trim().is_empty());
        if let Some(encrypted_content) = encrypted.as_ref()
            && !openai_encrypted_content_is_sendable(encrypted_content)
        {
            crate::logging::warn(&format!(
                "[compaction] OpenAI native compaction returned oversized encrypted_content ({} chars); falling back to text summary",
                encrypted_content.len(),
            ));
        } else if encrypted.is_some()
            || native
                .summary_text
                .as_deref()
                .is_some_and(|text| !text.trim().is_empty() && !looks_like_refusal(text))
        {
            return Ok(CompactionResult {
                summary_text: native.summary_text.unwrap_or_default(),
                openai_encrypted_content: encrypted,
                duration_ms: start.elapsed().as_millis() as u64,
                summarized_messages: messages.len(),
            });
        }
    }

    anyhow::ensure!(
        !requires_native,
        "Text compaction cannot preserve encrypted history without a text summary"
    );
    // Reserve room for the summary without crowding out the input on small models.
    let window = provider.context_window();
    let output_reserve = 4_000.min(window / 2);
    let max_prompt_bytes = (window - output_reserve).saturating_mul(CHARS_PER_TOKEN);
    let (prompt, summarized_messages) =
        jcode_compaction_core::build_compaction_prompt_with_coverage(
            &messages,
            existing_summary.as_ref(),
            max_prompt_bytes,
            focus.as_deref(),
        );
    anyhow::ensure!(
        summarized_messages > 0,
        "Compaction prompt budget cannot fit the previous summary, instructions and a complete turn"
    );

    // Generate summary using simple completion
    let (summary, usage) = provider
        .complete_simple_with_usage(
            &prompt,
            "You are a helpful assistant that summarizes conversations.",
        )
        .await
        .inspect_err(|error| {
            crate::telemetry::record_simple_completion_failure_usage(
                None,
                crate::telemetry::UsageSource::Compaction,
                error,
            );
        })?;
    crate::telemetry::record_simple_completion_usage(
        None,
        provider.name(),
        &provider.model(),
        crate::telemetry::UsageSource::Compaction,
        usage,
    );

    Ok(CompactionResult {
        summary_text: validate_compaction_summary(summary)?,
        openai_encrypted_content: None,
        duration_ms: start.elapsed().as_millis() as u64,
        summarized_messages,
    })
}

/// Reject summaries that cannot stand in for the messages they replace, such
/// as empty output or a provider refusal (issue #2089). Returning an error makes
/// compaction keep the original messages instead of dropping them.
pub(super) fn validate_compaction_summary(summary: String) -> Result<String> {
    let trimmed = summary.trim();
    if trimmed.is_empty() {
        anyhow::bail!("compaction summary rejected: provider returned empty text");
    }
    if looks_like_refusal(trimmed) {
        let preview: String = trimmed.chars().take(120).collect();
        anyhow::bail!(
            "compaction summary rejected: provider refusal: {:?}",
            preview
        );
    }
    Ok(summary)
}

pub(super) fn looks_like_refusal(text: &str) -> bool {
    // Only inspect the opening so a real summary that mentions an earlier
    // refusal later on is still accepted.
    let head: String = text.chars().take(160).collect::<String>().to_lowercase();
    let head = head.replace('\u{2019}', "'");
    const PATTERNS: [&str; 8] = [
        "i'm sorry, but i can",
        "i am sorry, but i can",
        "sorry, but i can't",
        "sorry, i can't",
        "i cannot assist with",
        "i can't assist with",
        "i can't help with",
        "i'm unable to help with",
    ];
    // Short replies are refusals if they contain a pattern anywhere. Longer
    // ones only if they open with it.
    if text.chars().count() < 300 {
        PATTERNS.iter().any(|pattern| head.contains(pattern))
    } else {
        PATTERNS.iter().any(|pattern| head.starts_with(pattern))
    }
}
