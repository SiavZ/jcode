// Purpose: Convert a stored session into a replay timeline of messages, tool events, swarm events and memory injections.
// Invariants: Use stored timestamps for pacing when present, fall back to estimates otherwise, and insert memory injections before their recorded message.
// Outbound module/file tree:
// crates/jcode-app-core/src/replay/export.rs
// ├── crates/jcode-app-core/src/replay.rs
// └── external: serde_json [runtime]
use super::*;

/// Export a session to a replay timeline.
///
/// Uses stored timestamps for real pacing, falls back to estimates.
/// Memory injections from `session.memory_injections` are inserted at the
/// correct positions based on their `before_message` index.
pub fn export_timeline(session: &Session) -> Vec<TimelineEvent> {
    let mut events = Vec::new();
    let mut t: u64 = 0;
    let session_start = session.created_at;

    // Track tool IDs for pairing ToolUse → ToolResult
    let mut pending_tools: Vec<(String, String, serde_json::Value)> = Vec::new(); // (id, name, input)

    // Track memory injections by message index
    let mut memory_by_msg: std::collections::HashMap<usize, Vec<_>> =
        std::collections::HashMap::new();
    for inj in &session.memory_injections {
        if let Some(idx) = inj.before_message {
            memory_by_msg.entry(idx).or_default().push(inj);
        }
    }

    for (msg_idx, msg) in session.messages.iter().enumerate() {
        // Insert memory injections before this message
        if let Some(injs) = memory_by_msg.get(&msg_idx) {
            for inj in injs {
                events.push(TimelineEvent {
                    t,
                    kind: TimelineEventKind::MemoryInjection {
                        summary: inj.summary.clone(),
                        content: inj.content.clone(),
                        count: inj.count,
                    },
                });
                t += 500; // Brief pause after memory injection
            }
        }

        // Advance time based on stored timestamp
        if let Some(ts) = msg.timestamp {
            let offset = ts
                .signed_duration_since(session_start)
                .num_milliseconds()
                .max(0) as u64;
            if offset > t {
                t = offset;
            }
        }

        match msg.role {
            Role::User => {
                // Check if this is a tool result
                let mut has_tool_result = false;
                for block in &msg.content {
                    if let ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } = block
                    {
                        has_tool_result = true;
                        // Find matching tool start
                        let tool_name = pending_tools
                            .iter()
                            .find(|(id, _, _)| id == tool_use_id)
                            .map(|(_, name, _)| name.clone())
                            .unwrap_or_else(|| "tool".to_string());

                        // Use stored duration or estimate
                        let duration_ms = msg.tool_duration_ms.unwrap_or(500);

                        events.push(TimelineEvent {
                            t,
                            kind: TimelineEventKind::ToolDone {
                                name: tool_name,
                                output: truncate_for_timeline(content),
                                is_error: is_error.unwrap_or(false),
                            },
                        });
                        t += duration_ms.min(100); // Small gap after tool result
                        pending_tools.retain(|(id, _, _)| id != tool_use_id);
                    }
                }

                if !has_tool_result {
                    // Regular user message
                    let text = extract_text(&msg.content);
                    if !text.is_empty() {
                        events.push(TimelineEvent {
                            t,
                            kind: TimelineEventKind::UserMessage { text },
                        });
                        t += 300; // Brief pause after user message
                    }
                }
            }
            Role::Assistant => {
                let text = extract_text(&msg.content);
                let tool_uses: Vec<_> = msg
                    .content
                    .iter()
                    .filter_map(|b| {
                        if let ContentBlock::ToolUse {
                            id, name, input, ..
                        } = b
                        {
                            Some((id.clone(), name.clone(), input.clone()))
                        } else {
                            None
                        }
                    })
                    .collect();

                // Even a hidden/reasoning-only response is a request boundary.
                // Preserve its accounting without adding a pause to the replay.
                let duration = if text.is_empty() && tool_uses.is_empty() {
                    0
                } else {
                    800
                };
                events.push(TimelineEvent {
                    t,
                    kind: TimelineEventKind::Thinking {
                        duration,
                        usage_unavailable: msg.token_usage.is_none(),
                    },
                });
                t += duration;

                // Stream text
                if !text.is_empty() {
                    let speed = 80;
                    let stream_duration_ms = (text.len() as u64 * 1000) / (speed * 4); // ~4 chars/token
                    events.push(TimelineEvent {
                        t,
                        kind: TimelineEventKind::StreamText {
                            text: text.clone(),
                            speed,
                        },
                    });
                    t += stream_duration_ms;
                }

                // Token usage
                if let Some(ref usage) = msg.token_usage {
                    events.push(TimelineEvent {
                        t,
                        kind: TimelineEventKind::TokenUsage {
                            input: usage.input_tokens,
                            output: usage.output_tokens,
                            prompt_tokens: usage.prompt_tokens,
                            cache_read: usage.cache_read_input_tokens,
                            cache_creation: usage.cache_creation_input_tokens,
                            partial: usage.partial,
                            response_only: usage.response_only,
                            unpriced: usage.unpriced,
                            metered_cost_nanos: usage.response_cost_nanos(),
                        },
                    });
                }

                // Tool calls
                for (id, name, input) in &tool_uses {
                    events.push(TimelineEvent {
                        t,
                        kind: TimelineEventKind::ToolStart {
                            name: name.clone(),
                            input: input.clone(),
                        },
                    });
                    pending_tools.push((id.clone(), name.clone(), input.clone()));
                    t += 200; // Small gap between tool starts
                }

                // Done if no pending tools
                if tool_uses.is_empty() {
                    events.push(TimelineEvent {
                        t,
                        kind: TimelineEventKind::Done,
                    });
                    t += 200;
                }
            }
        }

        // A contentless request has no assistant row. Replay its boundary at
        // the surviving anchor without changing either neighboring receipt.
        if session.has_omitted_response_after(&msg.id) {
            events.push(TimelineEvent {
                t,
                kind: TimelineEventKind::Thinking {
                    duration: 0,
                    usage_unavailable: true,
                },
            });
        }
    }

    // Final done if we haven't emitted one
    if !events.is_empty() {
        let last_is_done = events
            .last()
            .is_some_and(|e| matches!(e.kind, TimelineEventKind::Done));
        if !last_is_done {
            events.push(TimelineEvent {
                t,
                kind: TimelineEventKind::Done,
            });
        }
    }

    for replay_event in &session.replay_events {
        let offset = replay_event
            .timestamp
            .signed_duration_since(session_start)
            .num_milliseconds()
            .max(0) as u64;
        let kind = match &replay_event.kind {
            StoredReplayEventKind::DisplayMessage {
                role,
                title,
                content,
            } => TimelineEventKind::DisplayMessage {
                role: role.clone(),
                title: title.clone(),
                content: content.clone(),
            },
            StoredReplayEventKind::SwarmStatus { members } => TimelineEventKind::SwarmStatus {
                members: members.clone(),
            },
            StoredReplayEventKind::SwarmPlan {
                swarm_id,
                version,
                items,
                participants,
                reason,
            } => TimelineEventKind::SwarmPlan {
                swarm_id: swarm_id.clone(),
                version: *version,
                items: items.clone(),
                participants: participants.clone(),
                reason: reason.clone(),
            },
        };
        events.push(TimelineEvent { t: offset, kind });
    }

    events.sort_by_key(|event| event.t);
    cap_initial_replay_idle(&mut events);

    events
}

fn extract_text(blocks: &[ContentBlock]) -> String {
    let mut text = String::new();
    for block in blocks {
        if let ContentBlock::Text { text: t, .. } = block {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(t);
        }
    }
    text
}

fn truncate_for_timeline(s: &str) -> String {
    if s.len() > 500 {
        let mut end = 497;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}...", &s[..end])
    } else {
        s.to_string()
    }
}
