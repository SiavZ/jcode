// Purpose: Replace a judge session transcript with a user-visible mirror of its parent conversation.
// Invariants: Only judge or autojudge sessions with a loadable parent are rewritten, and reasoning blocks and detailed tool output never reach the judge transcript.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_review/transcript.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

fn is_judge_session_title(title: Option<&str>) -> bool {
    matches!(title, Some("judge" | "autojudge"))
}

fn judge_transcript_text_message(role: Role, text: String) -> StoredMessage {
    StoredMessage {
        id: id::new_id("message"),
        role,
        content: vec![ContentBlock::Text {
            text,
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }
}

fn truncate_judge_visible_text(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let truncated: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", truncated.trim_end())
}

fn judge_visible_value_summary(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::Bool(v) => Some(v.to_string()),
        serde_json::Value::Number(v) => Some(v.to_string()),
        serde_json::Value::String(v) => Some(truncate_judge_visible_text(v, 120)),
        serde_json::Value::Array(values) => Some(format!(
            "{} item{}",
            values.len(),
            if values.len() == 1 { "" } else { "s" }
        )),
        serde_json::Value::Object(map) => Some(format!(
            "{} field{}",
            map.len(),
            if map.len() == 1 { "" } else { "s" }
        )),
    }
}

fn judge_visible_tool_summary(tool: &ToolCall) -> Option<String> {
    let obj = tool.input.as_object()?;
    let preferred_keys = [
        "file_path",
        "command",
        "pattern",
        "query",
        "url",
        "path",
        "subject",
        "channel",
        "action",
        "description",
        "task_id",
        "target_session",
        "to_session",
        "model",
        "reason",
    ];
    let mut parts = Vec::new();
    for key in preferred_keys {
        let Some(value) = obj.get(key) else {
            continue;
        };
        let Some(summary) = judge_visible_value_summary(value) else {
            continue;
        };
        if summary.is_empty() {
            continue;
        }
        parts.push(format!("{}={}", key, summary));
        if parts.len() >= 2 {
            break;
        }
    }

    if parts.is_empty() {
        if obj.contains_key("patch_text") {
            let lines = obj
                .get("patch_text")
                .and_then(|v| v.as_str())
                .map(|text| text.lines().count())
                .unwrap_or(0);
            return Some(format!("patch_text={} lines", lines));
        }
        if obj.contains_key("tool_calls") {
            let count = obj
                .get("tool_calls")
                .and_then(|v| v.as_array())
                .map(|items| items.len())
                .unwrap_or(0);
            return Some(format!(
                "tool_calls={} item{}",
                count,
                if count == 1 { "" } else { "s" }
            ));
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

fn build_judge_visible_transcript_messages(parent_session: &Session) -> Vec<StoredMessage> {
    let mut transcript = Vec::new();

    // The judge sees only what the user saw as the answer. Rendering honors the
    // user's `reasoning_display` mode, so strip reasoning up front rather than
    // letting a `Full` display preference leak hidden reasoning to the judge.
    let mut visible_parent = parent_session.clone();
    let mut messages = std::mem::take(&mut visible_parent.messages);
    for message in &mut messages {
        message.content.retain(|block| {
            !matches!(
                block,
                ContentBlock::Reasoning { .. }
                    | ContentBlock::ReasoningTrace { .. }
                    | ContentBlock::AnthropicThinking { .. }
                    | ContentBlock::OpenAIReasoning { .. }
            )
        });
    }
    visible_parent.replace_messages(messages);

    for rendered in crate::session::render_messages(&visible_parent) {
        match rendered.role.as_str() {
            "user" => {
                if !rendered.content.trim().is_empty() {
                    transcript.push(judge_transcript_text_message(
                        Role::User,
                        rendered.content.trim().to_string(),
                    ));
                }
            }
            "assistant" => {
                let mut text = rendered.content.trim().to_string();
                if !rendered.tool_calls.is_empty() {
                    let visible_tools = rendered
                        .tool_calls
                        .iter()
                        .map(|name| format!("`{}`", name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    if text.is_empty() {
                        text = format!(
                            "Visible tool call{}: {}",
                            if rendered.tool_calls.len() == 1 {
                                ""
                            } else {
                                "s"
                            },
                            visible_tools
                        );
                    } else {
                        text.push_str(&format!(
                            "\n\nVisible tool call{}: {}",
                            if rendered.tool_calls.len() == 1 {
                                ""
                            } else {
                                "s"
                            },
                            visible_tools
                        ));
                    }
                }
                if !text.trim().is_empty() {
                    transcript.push(judge_transcript_text_message(Role::Assistant, text));
                }
            }
            "tool" => {
                let text = if let Some(tool) = rendered.tool_data.as_ref() {
                    let status = if rendered.content.trim_start().starts_with("Error:")
                        || rendered.content.trim_start().starts_with("error:")
                        || rendered.content.trim_start().starts_with("Failed:")
                    {
                        "failed"
                    } else {
                        "completed"
                    };
                    let summary = judge_visible_tool_summary(tool)
                        .map(|summary| format!(" - {}", summary))
                        .unwrap_or_default();
                    format!(
                        "Visible tool call: `{}`{} ({}). Detailed tool output is intentionally omitted from this judge transcript.",
                        tool.name, summary, status
                    )
                } else {
                    "Visible tool call completed. Detailed tool output is intentionally omitted from this judge transcript.".to_string()
                };
                transcript.push(judge_transcript_text_message(Role::Assistant, text));
            }
            "system" => {}
            _ => {}
        }
    }

    transcript
}

pub(super) fn apply_judge_visible_context_if_needed(
    session: &mut Session,
    title_override: Option<&str>,
) {
    let effective_title = title_override.or(session.title.as_deref());
    if !is_judge_session_title(effective_title) {
        return;
    }

    let Some(parent_session_id) = session.parent_id.clone() else {
        return;
    };
    let Ok(parent_session) = Session::load(&parent_session_id) else {
        return;
    };

    let transcript = build_judge_visible_transcript_messages(&parent_session);
    session.replace_messages(transcript);
    session.retain_as_context();
    session.compaction = None;
    session.provider_session_id = None;
}
