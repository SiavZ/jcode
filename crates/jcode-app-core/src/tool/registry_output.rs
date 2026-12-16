//! Purpose: Check tool results against the remaining context budget and the per-result token ceiling.
//! Invariants: Oversized results require opt-in for truncation and exhausted context always refuses them. Truncation respects UTF-8 boundaries.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/tool/registry_output.rs
//! ├── crates/jcode-app-core/src/tool/large_output.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-base/src/compaction.rs
//! ├── crates/jcode-base/src/logging.rs
//! └── crates/jcode-base/src/util.rs

use super::*;

impl Registry {
    /// Estimate token count for a string (chars / 4, matching compaction heuristic)
    fn estimate_tokens(s: &str) -> usize {
        crate::util::estimate_tokens(s)
    }

    /// Maximum fraction of context budget a single tool output may occupy.
    /// Even if we have room, a single output shouldn't dominate the context.
    const SINGLE_OUTPUT_MAX_FRACTION: f32 = 0.30;

    /// Hard ceiling on a single tool output, independent of context budget.
    ///
    /// A fraction alone is not enough. On a model reporting a 1M-token window,
    /// 30% permits a 300k-token single result, so a repo-wide grep sailed
    /// through the guard and cost 233k tokens in one call. No individual tool
    /// result is worth that much of any window: past roughly 50k tokens the
    /// caller is reading a haystack, not an answer, and should narrow the query.
    /// The effective ceiling is the smaller of this and the budget fraction, so
    /// small windows still get proportional protection.
    pub(super) const SINGLE_OUTPUT_MAX_TOKENS: usize = 50_000;

    /// Message returned instead of an oversized tool result.
    ///
    /// It has one job: make the price legible and the retry obvious. The caller
    /// gets the exact cost, what would survive truncation, the cheap fixes, and
    /// the exact flag to pass if they really want the whole thing.
    fn oversized_output_refusal(
        output_tokens: usize,
        affordable_tokens: usize,
        current_tokens: usize,
        budget: usize,
    ) -> String {
        let percent_of_budget = if budget > 0 {
            (output_tokens as f32 / budget as f32) * 100.0
        } else {
            0.0
        };
        format!(
            "{OUTPUT_WITHHELD_MARKER}: this result is ~{output}k tokens ({percent:.0}% of the \
             {budget}k context budget, of which {used}k is already used), so it was not \
             returned. Nothing was added to the context except this message.\n\n\
             Narrow the request first: add or tighten `path`, `glob`, or `type`, set \
             `max_files`/`max_regions`, use `paths_only` when you only need locations, or \
             read a specific line range. A targeted query is almost always the better \
             answer than a truncated dump.\n\n\
             If you genuinely need this output and accept the token cost, repeat the same \
             call unchanged as your next call (or add `\"accept_large_output\": true`). That \
             returns the first ~{affordable}k tokens and permanently spends them from this \
             session's context.",
            output = output_tokens as f32 / 1000.0,
            percent = percent_of_budget,
            budget = budget / 1000,
            used = current_tokens / 1000,
            affordable = affordable_tokens as f32 / 1000.0,
        )
    }

    /// Maximum fraction of context budget a single tool output may consume.
    /// Outputs that would push total context beyond this are truncated.
    const CONTEXT_GUARD_THRESHOLD: f32 = 0.90;

    /// Check if a tool output would overflow the context window and truncate if needed.
    /// Returns the (possibly truncated) output.
    ///
    /// An oversized result is **refused** rather than truncated. Truncating by
    /// default was the worse failure: the caller still paid the full remaining
    /// context for a prefix that usually did not contain the answer, and the
    /// damage was already done by the time they read the warning. Refusing costs
    /// a few dozen tokens, states the price, and lets the caller either narrow
    /// the query or knowingly pay by passing `accept_large_output`.
    pub(super) async fn guard_context_overflow(
        &self,
        tool_name: &str,
        output: ToolOutput,
        accept_large_output: bool,
    ) -> ToolOutput {
        let compaction = self.compaction.read().await;
        let budget = compaction.token_budget();
        if budget == 0 {
            return output;
        }

        let current_tokens = compaction.effective_token_count();
        let output_tokens = Self::estimate_tokens(&output.output);

        // Check 1: Would adding this output push us over the safety threshold?
        let projected = current_tokens + output_tokens;
        let threshold_tokens = (budget as f32 * Self::CONTEXT_GUARD_THRESHOLD) as usize;

        // Check 2: Is this single output unreasonably large? Proportional to the
        // budget, but also absolutely capped, because 30% of a 1M-token window is
        // 300k tokens and no single tool result is worth that.
        let single_max_tokens = ((budget as f32 * Self::SINGLE_OUTPUT_MAX_FRACTION) as usize)
            .min(Self::SINGLE_OUTPUT_MAX_TOKENS);

        let needs_truncation = projected > threshold_tokens || output_tokens > single_max_tokens;

        if !needs_truncation {
            return output;
        }

        // Past the safety threshold there is no room left to spend, so opting in
        // cannot buy anything: returning a slice would push the conversation over
        // the window instead of merely being expensive. Refuse outright, and say
        // how to make room. This is checked before computing an affordable size
        // so the outcome does not depend on budget arithmetic happening to land
        // under a character floor.
        if current_tokens >= threshold_tokens {
            crate::logging::info(&format!(
                "Context guard: refused {} output of ~{}k tokens, context exhausted \
                 ({}k/{}k)",
                tool_name,
                output_tokens / 1000,
                current_tokens / 1000,
                budget / 1000,
            ));
            return ToolOutput {
                output: format!(
                    "⚠️ CONTEXT LIMIT REACHED: cannot return this tool output (~{:.0}k tokens) \
                     because the context window is nearly full ({:.0}k/{}k tokens). \
                     accept_large_output does not apply here: there is no room left to spend. \
                     Use /compact to free space, then retry with a narrower query.",
                    output_tokens as f32 / 1000.0,
                    current_tokens as f32 / 1000.0,
                    budget / 1000,
                ),
                title: output.title,
                metadata: output.metadata,
                images: output.images,
            };
        }

        // How much of this output the remaining context could absorb.
        let max_tokens = (threshold_tokens - current_tokens).min(single_max_tokens);

        // Convert token limit back to approximate character limit
        let max_chars = max_tokens * 4;

        if output.output.len() <= max_chars {
            return output;
        }

        if !accept_large_output {
            crate::logging::info(&format!(
                "Context guard: refused {} output of ~{}k tokens \
                 (context: {}k/{}k, {:.0}% used); caller may retry with accept_large_output",
                tool_name,
                output_tokens / 1000,
                current_tokens / 1000,
                budget / 1000,
                (current_tokens as f32 / budget as f32) * 100.0,
            ));
            return ToolOutput {
                output: Self::oversized_output_refusal(
                    output_tokens,
                    max_tokens,
                    current_tokens,
                    budget,
                ),
                title: output.title,
                metadata: output.metadata,
                images: output.images,
            };
        }

        crate::logging::info(&format!(
            "Context guard: truncating {} output from ~{}k to ~{}k tokens \
             (context: {}k/{}k, {:.0}% used)",
            tool_name,
            output_tokens / 1000,
            max_tokens / 1000,
            current_tokens / 1000,
            budget / 1000,
            (current_tokens as f32 / budget as f32) * 100.0,
        ));

        // Truncate the output, keeping the beginning (usually most relevant)
        // Keep the beginning, which is usually the most relevant part, and leave
        // headroom for the notice itself. `max_chars` is at least 800 here: the
        // exhaustion check above already returned for anything tighter.
        let kept = &output.output[..output
            .output
            .floor_char_boundary(max_chars.saturating_sub(150))];
        let truncated = format!(
            "{}\n\n⚠️ OUTPUT TRUNCATED: you passed accept_large_output, so this ~{:.0}k \
             token result was returned truncated instead of withheld \
             ({:.0}k/{}k tokens were already used). Only the first ~{:.0}k tokens are \
             above, and they are now spent from this session's context. If the answer \
             is not in them, narrow the query rather than repeating this call.",
            kept,
            output_tokens as f32 / 1000.0,
            current_tokens as f32 / 1000.0,
            budget / 1000,
            max_tokens as f32 / 1000.0,
        );

        ToolOutput {
            output: truncated,
            title: output.title,
            metadata: output.metadata,
            images: output.images,
        }
    }
}
