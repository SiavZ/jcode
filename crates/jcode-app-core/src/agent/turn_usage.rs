// Purpose: Aggregate assistant usage from the turn start and dispatch start and completion hooks.
// Invariants: Require complete checked totals and bound the prompt and error text sent to hooks.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_usage.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/provider/settings.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_usage.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// └── crates/jcode-app-core/src/agent/turn_token_usage_tests.rs
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TurnTokenUsage {
    pub(super) prompt_tokens: Option<u64>,
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) cache_read_input_tokens: Option<u64>,
    pub(super) cache_creation_input_tokens: Option<u64>,
}

pub(super) fn turn_token_usage_after(
    messages: &[crate::session::StoredMessage],
    start_message_index: usize,
) -> Option<TurnTokenUsage> {
    let mut usage = TurnTokenUsage {
        prompt_tokens: Some(0),
        input_tokens: 0,
        output_tokens: 0,
        cache_read_input_tokens: Some(0),
        cache_creation_input_tokens: Some(0),
    };
    let mut saw_usage = false;

    for message in messages.iter().skip(start_message_index) {
        if !matches!(&message.role, Role::Assistant) {
            continue;
        }
        // The hook has no coverage field. A missing, partial or last-response
        // round makes the required totals unknown, even if others reported usage.
        let message_usage = message
            .token_usage
            .as_ref()
            .filter(|u| !u.partial && !u.response_only)?;

        saw_usage = true;
        let add = |acc: Option<u64>, v: Option<u64>| acc?.checked_add(v?);
        usage.prompt_tokens = add(usage.prompt_tokens, message_usage.prompt_tokens);
        usage.input_tokens = usage.input_tokens.checked_add(message_usage.input_tokens)?;
        usage.output_tokens = usage
            .output_tokens
            .checked_add(message_usage.output_tokens)?;
        usage.cache_read_input_tokens = add(
            usage.cache_read_input_tokens,
            message_usage.cache_read_input_tokens,
        );
        usage.cache_creation_input_tokens = add(
            usage.cache_creation_input_tokens,
            message_usage.cache_creation_input_tokens,
        );
    }

    saw_usage.then_some(usage)
}

impl Agent {
    /// Fire the `turn_start` observer hook when a turn begins, before the model
    /// starts generating (and before the first `pre_tool`). This lets external
    /// integrations (terminal multiplexers, status bars) detect that the agent
    /// is actively working during the otherwise-invisible window between prompt
    /// submission and the first tool call. No-op (without building the payload)
    /// when the hook is not configured.
    pub(super) fn fire_turn_start_hook(&self, source: &str) {
        if !crate::hooks::hook_configured("turn_start") {
            return;
        }
        let mut event = crate::hooks::HookEvent::new("turn_start")
            .session_id(self.session.id.clone())
            .field("MODEL", self.provider_model())
            .field("SOURCE", source.to_string());
        if let Some(cwd) = self.working_dir() {
            event = event.cwd(cwd);
        }
        crate::hooks::dispatch_observer(event);
    }

    /// Fire the `turn_end` observer hook with turn outcome metadata.
    /// No-op (without building the payload) when the hook is not configured.
    pub(super) fn fire_turn_end_hook<T>(
        &self,
        result: &Result<T>,
        started_at: Instant,
        start_message_index: usize,
    ) {
        if !crate::hooks::hook_configured("turn_end") {
            return;
        }
        // A turn of deliberate empty replies (a stale provider wake) did no
        // work; a completion hook would announce a second finish.
        if result.is_ok() && self.last_turn_no_reply {
            return;
        }
        let status = if result.is_ok() { "ok" } else { "error" };
        let mut event = crate::hooks::HookEvent::new("turn_end")
            .session_id(self.session.id.clone())
            .field("STATUS", status)
            .field("DURATION_MS", started_at.elapsed().as_millis().to_string())
            .field("MODEL", self.provider_model());
        if let Some(cwd) = self.working_dir() {
            event = event.cwd(cwd);
        }
        if let Some(text) = self.latest_assistant_text_after(start_message_index) {
            const LAST_TEXT_LIMIT: usize = 4000;
            let snippet: String = text.chars().take(LAST_TEXT_LIMIT).collect();
            event = event.field("LAST_ASSISTANT_TEXT", snippet);
        }
        if !self.session.has_omitted_response_since(start_message_index)
            && let Some(usage) = turn_token_usage_after(&self.session.messages, start_message_index)
        {
            if let Some(value) = usage.prompt_tokens {
                event = event.field("PROMPT_TOKENS", value.to_string());
            }
            event = event
                .field("INPUT_TOKENS", usage.input_tokens.to_string())
                .field("OUTPUT_TOKENS", usage.output_tokens.to_string());
            if let Some(value) = usage.cache_read_input_tokens {
                event = event.field("CACHE_READ_TOKENS", value.to_string());
            }
            if let Some(value) = usage.cache_creation_input_tokens {
                event = event.field("CACHE_WRITE_TOKENS", value.to_string());
            }
        }
        if let Err(error) = result {
            const ERROR_LIMIT: usize = 1000;
            let message: String = error.to_string().chars().take(ERROR_LIMIT).collect();
            event = event.field("ERROR", message);
        }
        crate::hooks::dispatch_observer(event);
    }
}
