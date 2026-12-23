// Purpose: Collect token usage for a run and write its JSON and NDJSON output.
// Invariants: A partial or overflowed sum is never reported as a total.
// Outbound module/file tree:
// src/cli/commands_json_output.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: serde_json [runtime]
// ├── src/cli/commands.rs
// └── src/cli/commands/json_output_usage_tests.rs
use super::*;

/// Totals for the assistant rounds recorded during this invocation, including
/// tool rounds and auto-pokes. Live `tokens` snapshots can repeat or be revised.
#[derive(Debug, Serialize)]
pub(super) struct RunUsage {
    input_tokens: u64,
    output_tokens: u64,
    prompt_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    /// Estimated metered API value in billionths of a USD, not a bill.
    #[serde(skip_serializing_if = "Option::is_none")]
    metered_cost_nanos: Option<u64>,
}

impl RunUsage {
    pub(super) fn collect(
        agent: &crate::agent::Agent,
        provider: &dyn crate::provider::Provider,
        start: usize,
    ) -> Option<Self> {
        // Remote agent loops can expose just the final answer locally.
        if provider.owns_agent_loop() || provider.relays_remote_agent_activity() {
            return None;
        }
        Self::from_session(agent.session_for_history(), start)
    }

    fn from_session(session: &session::Session, start: usize) -> Option<Self> {
        // The CLI records start before appending the prompt. The session check
        // takes the count *including* that prompt, not the last resumed row.
        if session.has_omitted_response_since(start.checked_add(1)?) {
            return None;
        }
        Self::from_messages(&session.messages, start)
    }

    fn from_messages(messages: &[session::StoredMessage], start: usize) -> Option<Self> {
        let mut rounds = messages
            .get(start..)?
            .iter()
            .filter(|row| row.role == crate::message::Role::Assistant)
            .peekable();
        rounds.peek()?;
        let mut totals = Self {
            input_tokens: 0,
            output_tokens: 0,
            prompt_tokens: Some(0),
            cache_read_input_tokens: Some(0),
            cache_creation_input_tokens: Some(0),
            metered_cost_nanos: Some(0),
        };
        // A partial sum is not a total. Preserve unknowns independently per metric.
        let add = |total: Option<u64>, count: Option<u64>| total?.checked_add(count?);
        for row in rounds {
            // A later provider change cannot fill missing rounds on a relay.
            let usage = row
                .token_usage
                .as_ref()
                .filter(|usage| !usage.partial && !usage.response_only)?;
            totals.input_tokens = totals.input_tokens.checked_add(usage.input_tokens)?;
            totals.output_tokens = totals.output_tokens.checked_add(usage.output_tokens)?;
            totals.prompt_tokens = add(totals.prompt_tokens, usage.prompt_tokens);
            totals.cache_read_input_tokens = add(
                totals.cache_read_input_tokens,
                usage.cache_read_input_tokens,
            );
            totals.cache_creation_input_tokens = add(
                totals.cache_creation_input_tokens,
                usage.cache_creation_input_tokens,
            );
            totals.metered_cost_nanos = add(totals.metered_cost_nanos, usage.response_cost_nanos());
        }
        Some(totals)
    }
}

impl NdjsonRunState {
    pub(super) fn write_done(
        &self,
        stdout: &mut impl Write,
        report: &RunCommandReport,
    ) -> Result<()> {
        // Completion and plain JSON share the authoritative final response,
        // never the last streamed preview (which can belong to a retry).
        let mut done = serde_json::to_value(report)?;
        done["type"] = "done".into();
        done["upstream_provider"] = serde_json::to_value(&self.upstream_provider)?;
        done["connection_type"] = serde_json::to_value(&self.connection_type)?;
        done["connection_phase"] = serde_json::to_value(&self.connection_phase)?;
        done["status_detail"] = serde_json::to_value(&self.status_detail)?;
        done["requested_service_tier"] = serde_json::to_value(&self.requested_service_tier)?;
        done["reported_service_tier"] = serde_json::to_value(&self.served_service_tier)?;
        done["service_tier_report_status"] =
            serde_json::to_value(self.service_tier_report_status())?;
        // Compatibility alias, not independent verification of the tier.
        done["served_service_tier"] = done["reported_service_tier"].clone();
        write_json_line(stdout, &done)
    }
}

pub(super) fn emit_ndjson_event(
    stdout: &mut impl Write,
    state: &mut NdjsonRunState,
    event: crate::protocol::ServerEvent,
) -> Result<()> {
    use crate::protocol::ServerEvent;

    match unwrap_turn_event(event) {
        ServerEvent::TextDelta { text } => {
            state.text.push_str(&text);
            write_json_line(
                stdout,
                &serde_json::json!({ "type": "text_delta", "text": text }),
            )
        }
        ServerEvent::TextReplace { text } => {
            state.text.truncate(state.attempt_start);
            state.text.push_str(&text);
            write_json_line(
                stdout,
                &serde_json::json!({ "type": "text_replace", "text": text }),
            )
        }
        ServerEvent::TextSuffixReplace { old_text, new_text } => {
            let pending = state.text.len() - state.attempt_start;
            if pending == 0 || old_text.len() <= pending {
                crate::message::replace_text_suffix(&mut state.text, &old_text, &new_text);
                if pending == 0 {
                    state.attempt_start = state.text.len();
                }
            }
            write_json_line(
                stdout,
                &serde_json::json!({
                    "type": "text_suffix_replace", "old_text": old_text, "new_text": new_text,
                }),
            )
        }
        ServerEvent::ToolStart { id, name } => write_json_line(
            stdout,
            &serde_json::json!({ "type": "tool_start", "id": id, "name": name }),
        ),
        ServerEvent::ToolInput { delta, .. } => write_json_line(
            stdout,
            &serde_json::json!({ "type": "tool_input", "delta": delta }),
        ),
        ServerEvent::ToolExec { id, name } => write_json_line(
            stdout,
            &serde_json::json!({ "type": "tool_exec", "id": id, "name": name }),
        ),
        ServerEvent::ToolDone {
            id,
            name,
            output,
            error,
        } => write_json_line(
            stdout,
            &serde_json::json!({
                "type": "tool_done",
                "id": id,
                "name": name,
                "output": output,
                "error": error,
            }),
        ),
        ServerEvent::TokenUsage {
            input,
            output,
            response_only,
            prompt_tokens,
            cache_read_input,
            cache_creation_input,
            cache_write_ttls,
            pricing,
            ..
        } => {
            let mut snapshot = serde_json::json!({
                "type": "tokens",
                "input": input,
                "output": output,
                "cache_read_input": cache_read_input,
                "cache_creation_input": cache_creation_input,
            });
            if response_only {
                snapshot["response_only"] = true.into();
            }
            if let Some(ttls) = cache_write_ttls {
                snapshot["cache_write_ttls"] = serde_json::json!(ttls);
            }
            if let Some(prompt) = prompt_tokens {
                snapshot["prompt_tokens"] = prompt.into();
            }
            if let Some(pricing) = pricing {
                snapshot["pricing"] = serde_json::to_value(pricing)?;
            }
            write_json_line(stdout, &snapshot)
        }
        ServerEvent::ServiceTierReported { requested, tier } => {
            state.requested_service_tier = requested.clone();
            state.served_service_tier = Some(tier.clone());
            write_json_line(
                stdout,
                &serde_json::json!({
                    "type": "service_tier",
                    "requested": requested,
                    "tier": tier,
                    "report_status": state.service_tier_report_status(),
                }),
            )
        }
        ServerEvent::ConnectionType { connection, .. } => {
            state.connection_type = Some(connection.clone());
            write_json_line(
                stdout,
                &serde_json::json!({ "type": "connection_type", "connection": connection }),
            )
        }
        ServerEvent::ConnectionPhase { phase } => {
            state.connection_phase = Some(phase.clone());
            write_json_line(
                stdout,
                &serde_json::json!({ "type": "connection_phase", "phase": phase }),
            )
        }
        ServerEvent::StatusDetail { detail } => {
            state.status_detail = Some(detail.clone());
            write_json_line(
                stdout,
                &serde_json::json!({ "type": "status_detail", "detail": detail }),
            )
        }
        event @ ServerEvent::RetryRollback { .. } => {
            state.text.truncate(state.attempt_start);
            write_json_line(stdout, &event)
        }
        ServerEvent::MessageEnd { stop_reason } => {
            // Tool input can still be rolled back until the provider finishes the message.
            state.attempt_start = state.text.len();
            write_json_line(
                stdout,
                &serde_json::json!({ "type": "message_end", "stop_reason": stop_reason }),
            )
        }
        ServerEvent::UpstreamProvider {
            provider,
            model,
            auth_method,
        } => {
            let mut event =
                serde_json::json!({ "type": "upstream_provider", "provider": provider });
            if let Some(model) = model {
                event["model"] = serde_json::json!(model);
                if let Some(method) = auth_method {
                    event["auth_method"] = serde_json::json!(method);
                }
            } else {
                state.upstream_provider = Some(provider.clone());
            }
            write_json_line(stdout, &event)
        }
        ServerEvent::SessionId { session_id } => {
            state.session_id = Some(session_id.clone());
            write_json_line(
                stdout,
                &serde_json::json!({ "type": "session", "session_id": session_id }),
            )
        }
        ServerEvent::Compaction {
            trigger,
            pre_tokens,
            messages_dropped,
            post_tokens,
            tokens_saved,
            duration_ms,
            messages_compacted,
            summary_chars,
            active_messages,
        } => write_json_line(
            stdout,
            &serde_json::json!({
                "type": "compaction",
                "trigger": trigger,
                "pre_tokens": pre_tokens,
                "messages_dropped": messages_dropped,
                "post_tokens": post_tokens,
                "tokens_saved": tokens_saved,
                "duration_ms": duration_ms,
                "messages_compacted": messages_compacted,
                "summary_chars": summary_chars,
                "active_messages": active_messages,
            }),
        ),
        ServerEvent::MemoryInjected {
            count,
            prompt_chars,
            computed_age_ms,
            ..
        } => write_json_line(
            stdout,
            &serde_json::json!({
                "type": "memory_injected",
                "count": count,
                "prompt_chars": prompt_chars,
                "computed_age_ms": computed_age_ms,
            }),
        ),
        ServerEvent::Interrupted => {
            write_json_line(stdout, &serde_json::json!({ "type": "interrupted" }))
        }
        ServerEvent::SoftInterruptInjected {
            content,
            display_role,
            point,
            tools_skipped,
            client_ids,
        } => write_json_line(
            stdout,
            &serde_json::json!({
                "type": "soft_interrupt_injected",
                "content": content,
                "display_role": display_role,
                "point": point,
                "tools_skipped": tools_skipped,
                "client_ids": client_ids,
            }),
        ),
        ServerEvent::BatchProgress { progress } => write_json_line(
            stdout,
            &serde_json::json!({ "type": "batch_progress", "progress": progress }),
        ),
        ServerEvent::Error {
            message,
            retry_after_secs,
            ..
        } => write_json_line(
            stdout,
            &serde_json::json!({
                "type": "error",
                "message": message,
                "retry_after_secs": retry_after_secs,
            }),
        ),
        ServerEvent::Ack { .. } | ServerEvent::Done { .. } | ServerEvent::Pong { .. } => Ok(()),
        _ => Ok(()),
    }
}

pub(super) fn write_json_line(stdout: &mut impl Write, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *stdout, value)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

#[cfg(test)]
#[path = "commands/json_output_usage_tests.rs"]
mod usage_tests;
