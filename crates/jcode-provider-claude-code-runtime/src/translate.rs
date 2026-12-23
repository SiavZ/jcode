// Purpose: Accumulate assistant text, reasoning and native tool blocks across partial and complete CLI messages.
// Invariants: Avoid duplicate output when a final assistant snapshot repeats streamed deltas.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate_tests.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate_tests.rs
// └── crates/jcode-provider-claude-code-runtime/src/turn.rs
//! stream-json stdout -> jcode `StreamEvent` translation.
//!
//! One [`Translator`] lives for one user turn. Control-channel lines
//! (`control_request`, `control_response`, `keep_alive`, ...) are handled by
//! the turn driver and never reach this module.

mod events;
mod limits;
pub use limits::{ClaudeCodeRateLimits, RateLimitWindow, rate_limit_error};

use jcode_message_types::StreamEvent;
use serde_json::Value;
use std::collections::HashSet;

/// jcode tool names the agent loop re-executes even for providers that run
/// tools internally. Display names must never collide with these.
pub const JCODE_REEXECUTED_TOOLS: &[&str] = &["selfdev", "desktop_selfdev", "communicate"];

/// Prefix Claude Code gives tools served by our in-process SDK MCP server.
pub const JCODE_MCP_PREFIX: &str = "mcp__jcode__";

/// Side effects of a translated line that the driver must act on.
#[derive(Debug, Default)]
pub struct LineOutcome {
    pub events: Vec<StreamEvent>,
    /// The turn's `result` arrived: the turn is over.
    pub turn_finished: bool,
    /// A new rate-limit snapshot to store.
    pub rate_limits: Option<ClaudeCodeRateLimits>,
    /// The CLI parks a rate-limited turn silently; the driver must stop it.
    pub rate_limit_rejected: bool,
    /// Session id announced by the CLI (`system/init`, `result`).
    pub session_id: Option<String>,
}

/// Translator state for one turn.
pub struct Translator {
    /// Messages (by API message id) whose text/thinking streamed as partials.
    streamed_messages: HashSet<String>,
    /// Messages whose usage was already reported.
    usage_reported: HashSet<String>,
    /// Tool use ids already surfaced (snapshots repeat).
    tool_uses_seen: HashSet<String>,
    current_stream_message: Option<String>,
    in_thinking: bool,
    emitted_text: bool,
    message_has_text: bool,
    emitted_any_usage: bool,
    auth_failed: bool,
    rate_limited: bool,
    last_stop_reason: Option<String>,
    /// Login command shown when authentication fails.
    login_hint: String,
    /// Account name in usage-limit errors.
    account: String,
    /// Latest limits this CLI child reported, this turn or an earlier one.
    known_limits: Option<ClaudeCodeRateLimits>,
    /// Model the child runs, which decides whether a per-model limit applies.
    model: String,
    /// Our turn's user message uuid; results for other turns are ignored.
    turn_uuid: Option<String>,
    now: fn() -> i64,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn str_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Display name for a Claude Code tool. `mcp__jcode__x` renders as `x`, unless
/// that would collide with a tool jcode re-executes.
pub fn display_tool_name(name: &str) -> String {
    if let Some(bare) = name.strip_prefix(JCODE_MCP_PREFIX)
        && !bare.is_empty()
        && !JCODE_REEXECUTED_TOOLS.contains(&bare)
    {
        return bare.to_string();
    }
    if JCODE_REEXECUTED_TOOLS.contains(&name) {
        return format!("claude_code_{name}");
    }
    name.to_string()
}

/// Flatten tool_result content (string or block array) to display text.
pub fn tool_result_text(content: Option<&Value>) -> String {
    match content {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => {
            let parts: Vec<String> = items
                .iter()
                .map(|item| match item.get("type").and_then(Value::as_str) {
                    Some("text") => str_field(item, "text").unwrap_or_default(),
                    Some("tool_reference") => format!(
                        "[tool loaded: {}]",
                        str_field(item, "tool_name").unwrap_or_default()
                    ),
                    Some("image") => "[image]".to_string(),
                    _ => item.to_string(),
                })
                .collect();
            parts.join("\n")
        }
        Some(other) => other.to_string(),
    }
}

fn usage_event(usage: &Value) -> Option<StreamEvent> {
    let get = |k: &str| usage.get(k).and_then(Value::as_u64);
    let input_tokens = get("input_tokens");
    let output_tokens = get("output_tokens");
    let cache_read_input_tokens = get("cache_read_input_tokens");
    let cache_creation_input_tokens = get("cache_creation_input_tokens");
    if input_tokens.is_none()
        && output_tokens.is_none()
        && cache_read_input_tokens.is_none()
        && cache_creation_input_tokens.is_none()
    {
        return None;
    }
    Some(StreamEvent::TokenUsage {
        input_tokens,
        output_tokens,
        cache_read_input_tokens,
        cache_creation_input_tokens,
    })
}

impl Translator {
    pub fn new(login_hint: impl Into<String>, turn_uuid: Option<String>) -> Self {
        Self {
            streamed_messages: HashSet::new(),
            usage_reported: HashSet::new(),
            tool_uses_seen: HashSet::new(),
            current_stream_message: None,
            in_thinking: false,
            emitted_text: false,
            message_has_text: false,
            emitted_any_usage: false,
            auth_failed: false,
            rate_limited: false,
            last_stop_reason: None,
            login_hint: login_hint.into(),
            account: "Claude Code".into(),
            known_limits: None,
            model: String::new(),
            turn_uuid,
            now: unix_now,
        }
    }

    /// Name `account` in usage-limit errors.
    pub fn for_account(mut self, account: impl Into<String>) -> Self {
        self.account = account.into();
        self
    }

    /// Start from the limits the same CLI child last reported, running `model`.
    /// Claude Code repeats a rejection without a new `rate_limit_event`; the
    /// error then keeps that reset time instead of none.
    pub fn with_known_limits(
        mut self,
        limits: Option<ClaudeCodeRateLimits>,
        model: String,
    ) -> Self {
        self.known_limits = limits;
        self.model = model;
        self
    }

    /// A newer report from the same child replaces the known limits.
    pub fn note_limits(&mut self, limits: &ClaudeCodeRateLimits) {
        self.known_limits = Some(limits.clone());
    }

    #[cfg(test)]
    pub(crate) fn with_clock(mut self, now: fn() -> i64) -> Self {
        self.now = now;
        self
    }

    /// Whether any visible assistant output was produced so far.
    pub fn produced_output(&self) -> bool {
        self.emitted_text || !self.tool_uses_seen.is_empty()
    }

    pub fn rate_limited(&self) -> bool {
        self.rate_limited
    }

    pub fn auth_failed(&self) -> bool {
        self.auth_failed
    }

    fn push_text(&mut self, out: &mut Vec<StreamEvent>, text: String) {
        if text.is_empty() {
            return;
        }
        if self.emitted_text && !self.message_has_text {
            out.push(StreamEvent::TextDelta("\n\n".into()));
        }
        self.emitted_text = true;
        self.message_has_text = true;
        out.push(StreamEvent::TextDelta(text));
    }

    fn close_thinking(&mut self, out: &mut Vec<StreamEvent>) {
        if self.in_thinking {
            self.in_thinking = false;
            out.push(StreamEvent::ThinkingEnd);
        }
    }

    fn handle_stream_event(&mut self, event: &Value, out: &mut Vec<StreamEvent>) {
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                let message = event.get("message");
                let id = message.and_then(|m| str_field(m, "id"));
                self.message_has_text = false;
                self.current_stream_message = id;
            }
            Some("content_block_start") => {
                let block = event.get("content_block");
                if block.and_then(|b| b.get("type")).and_then(Value::as_str) == Some("thinking") {
                    self.mark_streamed();
                    if !self.in_thinking {
                        self.in_thinking = true;
                        out.push(StreamEvent::ThinkingStart);
                    }
                }
            }
            Some("content_block_delta") => {
                let Some(delta) = event.get("delta") else {
                    return;
                };
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        self.mark_streamed();
                        self.close_thinking(out);
                        let text = str_field(delta, "text").unwrap_or_default();
                        self.push_text(out, text);
                    }
                    Some("thinking_delta") => {
                        self.mark_streamed();
                        let text = str_field(delta, "thinking").unwrap_or_default();
                        if !text.is_empty() {
                            if !self.in_thinking {
                                self.in_thinking = true;
                                out.push(StreamEvent::ThinkingStart);
                            }
                            out.push(StreamEvent::ThinkingDelta(text));
                        }
                    }
                    _ => {}
                }
            }
            Some("content_block_stop") => self.close_thinking(out),
            Some("message_delta") => {
                if let Some(reason) = event
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(Value::as_str)
                {
                    self.last_stop_reason = Some(reason.to_string());
                }
                if let Some(usage) = event.get("usage").and_then(usage_event) {
                    if let Some(id) = &self.current_stream_message {
                        self.usage_reported.insert(id.clone());
                    }
                    self.emitted_any_usage = true;
                    out.push(usage);
                }
            }
            Some("message_stop") => self.close_thinking(out),
            Some("error") => {
                let message = event
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Claude API stream error")
                    .to_string();
                out.push(StreamEvent::Error {
                    message,
                    retry_after_secs: None,
                });
            }
            _ => {}
        }
    }

    fn mark_streamed(&mut self) {
        if let Some(id) = &self.current_stream_message {
            self.streamed_messages.insert(id.clone());
        }
    }

    fn handle_assistant(&mut self, line: &Value, parent: bool, out: &mut Vec<StreamEvent>) {
        match line.get("error").and_then(Value::as_str) {
            Some("authentication_failed") => self.auth_failed = true,
            // A subagent's limit does not explain how the main turn ends.
            Some("rate_limit") if !parent => self.rate_limited = true,
            _ => {}
        }
        let Some(message) = line.get("message") else {
            return;
        };
        let blocks = message
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if parent {
            for block in &blocks {
                if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                    let name = str_field(block, "name").unwrap_or_default();
                    out.push(StreamEvent::StatusDetail {
                        detail: format!("Subagent: {}", display_tool_name(&name)),
                    });
                }
            }
            return;
        }
        let id = str_field(message, "id").unwrap_or_default();
        let streamed = self.streamed_messages.contains(&id);
        if self.current_stream_message.as_deref() != Some(id.as_str()) && !streamed {
            // Snapshot-only message (no partials): new message boundary.
            if self.current_stream_message.is_some() || self.emitted_text {
                self.message_has_text = false;
            }
            self.current_stream_message = Some(id.clone());
        }
        for block in &blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") if !streamed => {
                    self.close_thinking(out);
                    let text = str_field(block, "text").unwrap_or_default();
                    self.push_text(out, text);
                }
                Some("thinking") if !streamed => {
                    let text = str_field(block, "thinking").unwrap_or_default();
                    if !text.is_empty() {
                        out.push(StreamEvent::ThinkingStart);
                        out.push(StreamEvent::ThinkingDelta(text));
                        out.push(StreamEvent::ThinkingEnd);
                    }
                }
                Some("tool_use") => {
                    let tool_id = str_field(block, "id").unwrap_or_default();
                    if !self.tool_uses_seen.insert(tool_id.clone()) {
                        continue;
                    }
                    self.close_thinking(out);
                    let name = str_field(block, "name").unwrap_or_default();
                    let input = block.get("input").cloned().unwrap_or(Value::Null);
                    out.push(StreamEvent::ToolUseStart {
                        id: tool_id,
                        name: display_tool_name(&name),
                    });
                    out.push(StreamEvent::ToolInputDelta(input.to_string()));
                    out.push(StreamEvent::ToolUseEnd);
                }
                _ => {}
            }
        }
        if !streamed
            && !self.usage_reported.contains(&id)
            && let Some(usage) = message.get("usage").and_then(usage_event)
        {
            self.usage_reported.insert(id);
            self.emitted_any_usage = true;
            out.push(usage);
        }
    }

    fn handle_user(&mut self, line: &Value, out: &mut Vec<StreamEvent>) {
        let Some(blocks) = line
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            return;
        };
        for block in blocks {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            out.push(StreamEvent::ToolResult {
                tool_use_id: str_field(block, "tool_use_id").unwrap_or_default(),
                content: tool_result_text(block.get("content")),
                is_error: block
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
        }
    }
}

#[cfg(test)]
#[path = "translate_tests.rs"]
mod tests;
