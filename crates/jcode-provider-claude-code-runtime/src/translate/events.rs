// Purpose: Dispatch system, stream, user and result records and classify terminal failures.
// Invariants: Associate output with the active turn and preserve authentication and usage-limit context.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── crates/jcode-provider-claude-code-runtime/src/tasks_process_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate_tests.rs
// └── crates/jcode-provider-claude-code-runtime/src/turn.rs
use super::*;

impl Translator {
    /// Translate one parsed stdout line.
    pub fn handle(&mut self, line: &Value) -> LineOutcome {
        let mut out = LineOutcome::default();
        let parent = line
            .get("parent_tool_use_id")
            .map(|v| !v.is_null())
            .unwrap_or(false);
        match line.get("type").and_then(Value::as_str) {
            Some("stream_event") => {
                if !parent && let Some(event) = line.get("event") {
                    self.handle_stream_event(event, &mut out.events);
                }
            }
            Some("assistant") => self.handle_assistant(line, parent, &mut out.events),
            Some("user") => {
                if !parent {
                    self.handle_user(line, &mut out.events);
                }
            }
            Some("system") => self.handle_system(line, &mut out),
            Some("rate_limit_event") => {
                if let Some(info) = line.get("rate_limit_info") {
                    let limits = ClaudeCodeRateLimits::from_event(info, (self.now)());
                    if limits.is_rejected() {
                        self.close_thinking(&mut out.events);
                        out.events
                            .push(rate_limit_error(&limits, (self.now)(), &self.account));
                        out.rate_limit_rejected = true;
                        self.rate_limited = true;
                    }
                    self.note_limits(&limits);
                    out.rate_limits = Some(limits);
                }
            }
            Some("result") => self.handle_result(line, &mut out),
            Some("error") => {
                let message = line
                    .get("message")
                    .and_then(Value::as_str)
                    .or_else(|| line.get("error").and_then(Value::as_str))
                    .unwrap_or("Claude Code reported an error")
                    .to_string();
                out.events.push(StreamEvent::Error {
                    message,
                    retry_after_secs: None,
                });
            }
            Some("tool_progress") => {
                if let Some(name) = line.get("tool_name").and_then(Value::as_str) {
                    let secs = line
                        .get("elapsed_time_seconds")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    out.events.push(StreamEvent::StatusDetail {
                        detail: format!("{} running ({secs:.0}s)", display_tool_name(name)),
                    });
                }
            }
            _ => {}
        }
        out
    }

    fn handle_system(&mut self, line: &Value, out: &mut LineOutcome) {
        match line.get("subtype").and_then(Value::as_str) {
            Some("init") => {
                out.session_id = str_field(line, "session_id");
            }
            Some("compact_boundary") => {
                let meta = line.get("compact_metadata");
                out.events.push(StreamEvent::Compaction {
                    trigger: meta
                        .and_then(|m| str_field(m, "trigger"))
                        .unwrap_or_else(|| "auto".into()),
                    pre_tokens: meta
                        .and_then(|m| m.get("pre_tokens"))
                        .and_then(Value::as_u64),
                    openai_encrypted_content: None,
                });
            }
            Some("api_retry") => {
                let attempt = line.get("attempt").and_then(Value::as_u64).unwrap_or(0);
                let max = line.get("max_retries").and_then(Value::as_u64).unwrap_or(0);
                let status = line
                    .get("error_status")
                    .and_then(Value::as_u64)
                    .map_or_else(String::new, |s| format!(" ({s})"));
                out.events.push(StreamEvent::StatusDetail {
                    detail: format!("Claude API retry {attempt}/{max}{status}"),
                });
            }
            Some("status") => {
                if let Some(status) = line.get("status").and_then(Value::as_str)
                    && status == "compacting"
                {
                    out.events.push(StreamEvent::StatusDetail {
                        detail: "Claude Code is compacting the conversation".into(),
                    });
                }
            }
            Some("task_started") | Some("task_progress") => {
                if let Some(desc) = line
                    .get("description")
                    .or_else(|| line.get("summary"))
                    .and_then(Value::as_str)
                {
                    out.events.push(StreamEvent::StatusDetail {
                        detail: format!("Subagent: {desc}"),
                    });
                }
            }
            Some("local_command_output") => {
                if let Some(content) = line.get("content").and_then(Value::as_str) {
                    let content = content.to_string();
                    self.push_text(&mut out.events, content);
                }
            }
            _ => {}
        }
    }

    fn handle_result(&mut self, line: &Value, out: &mut LineOutcome) {
        if let (Some(ours), Some(uuids)) = (
            self.turn_uuid.as_deref(),
            line.get("user_message_uuids").and_then(Value::as_array),
        ) && !uuids.is_empty()
            && !uuids.iter().any(|u| u.as_str() == Some(ours))
        {
            return;
        }
        self.close_thinking(&mut out.events);
        out.turn_finished = true;
        out.session_id = str_field(line, "session_id");
        if !self.emitted_any_usage
            && let Some(usage) = line.get("usage").and_then(usage_event)
        {
            out.events.push(usage);
        }
        if let Some(error) = self.result_error(line) {
            out.events.push(error);
        }
        let stop_reason = str_field(line, "stop_reason").or(self.last_stop_reason.take());
        out.events.push(StreamEvent::MessageEnd { stop_reason });
    }

    fn result_error(&self, line: &Value) -> Option<StreamEvent> {
        let subtype = line.get("subtype").and_then(Value::as_str).unwrap_or("");
        let is_error = line
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let api_status = line.get("api_error_status").and_then(Value::as_u64);
        let terminal = line
            .get("terminal_reason")
            .and_then(Value::as_str)
            .unwrap_or("");
        let errors: Vec<String> =
            line.get("errors")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|e| !e.starts_with("[ede_diagnostic]"))
                        .map(str::to_string)
                        .collect()
                });
        #[allow(clippy::unwrap_or_default)] // Explicit for the swallowed-error ratchet.
        let result_text = str_field(line, "result").unwrap_or_else(String::new);

        if self.auth_failed || api_status == Some(401) {
            return Some(StreamEvent::Error {
                message: format!(
                    "Claude Code could not authenticate. Run `{}` and try again.",
                    self.login_hint
                ),
                retry_after_secs: None,
            });
        }
        if api_status == Some(529) {
            return Some(StreamEvent::Error {
                message: "Claude API is overloaded (529). Try again shortly.".into(),
                retry_after_secs: None,
            });
        }
        let interrupted = matches!(terminal, "aborted_tools" | "aborted_streaming")
            || errors.iter().any(|e| {
                let e = e.to_ascii_lowercase();
                e.contains("interrupt") || e.contains("aborted")
            });
        if interrupted {
            return None;
        }
        if !is_error && !subtype.starts_with("error") {
            return None;
        }
        if self.rate_limited && api_status.is_none_or(|s| s == 429) {
            // Only the assistant error flag: Claude Code repeats a rejection
            // without a new `rate_limit_event`. Never guess a reset time.
            let now = (self.now)();
            if let Some(limits) = &self.known_limits
                && limits.still_rejects(&self.model, now)
            {
                return Some(rate_limit_error(limits, now, &self.account));
            }
            return Some(StreamEvent::Error {
                message: format!(
                    "{} usage limit reached. Send the message again once the limit resets.",
                    self.account
                ),
                retry_after_secs: None,
            });
        }
        let detail = if !errors.is_empty() {
            errors.join("; ")
        } else if !result_text.is_empty() {
            result_text
        } else if !terminal.is_empty() {
            terminal.replace('_', " ")
        } else {
            subtype.replace('_', " ")
        };
        let status = api_status.map_or_else(String::new, |s| format!(" (HTTP {s})"));
        Some(StreamEvent::Error {
            message: format!("Claude Code error{status}: {detail}"),
            retry_after_secs: None,
        })
    }
}
