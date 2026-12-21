// Purpose: Normalize structured turns, bound recent history and save closed imported sessions.
// Invariants: Keep whole recent turns within byte and count limits. Preserve a longer or already imported snapshot on disk.
// Outbound module/file tree:
// crates/jcode-base/src/import/history.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-core/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/import/history.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/claude.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/import/transcript_tests.rs
// ├── crates/jcode-base/src/import/transcripts.rs
// ├── crates/jcode-base/src/import_sqlite_budget_tests.rs
// └── crates/jcode-base/src/import_tests.rs
use super::*;

// Keep enough recent context for a useful continuation while preventing an
// imported multi-hundred-message transcript from dominating first paint and
// every subsequent TUI frame. Roughly 256 KiB is also a comfortable provider
// context tail once the system prompt and tool schemas are added.
pub(super) const IMPORT_HISTORY_MAX_MESSAGES: usize = 160;
pub(super) const IMPORT_HISTORY_MAX_TEXT_BYTES: usize = 256 * 1024;
pub(super) const IMPORT_BLOCK_MAX_TEXT_BYTES: usize = 32 * 1024;

pub(super) fn truncate_import_text(text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let suffix = format!(
        "\n[... {} bytes omitted from imported history]",
        text.len() - max_bytes
    );
    let prefix_budget = max_bytes.saturating_sub(suffix.len());
    format!(
        "{}{}",
        jcode_core::util::truncate_str(&text, prefix_budget),
        suffix
    )
}

fn imported_message_text(blocks: &[ContentBlock], truncate_blocks: bool) -> (String, bool) {
    let mut parts = Vec::new();
    let mut changed = blocks.len() != 1;

    for block in blocks {
        let text = match block {
            ContentBlock::Text {
                text,
                cache_control,
            } => {
                changed |= cache_control.is_some();
                text.clone()
            }
            // Provider-native reasoning cannot safely be replayed under a
            // different provider and is not required to continue the visible
            // conversation. Dropping it also avoids importing large hidden
            // traces that would slow initial rendering and request building.
            ContentBlock::Reasoning { .. }
            | ContentBlock::ReasoningTrace { .. }
            | ContentBlock::AnthropicThinking { .. }
            | ContentBlock::OpenAIReasoning { .. }
            | ContentBlock::OpenAICompaction { .. }
            | ContentBlock::ToolReference { .. }
            | ContentBlock::ProviderNative { .. } => {
                changed = true;
                continue;
            }
            ContentBlock::ToolUse { name, input, .. } => {
                changed = true;
                let arguments = serde_json::to_string(input).unwrap_or_else(|_| "{}".to_string());
                format!("[Imported tool call: {name}]\n{arguments}")
            }
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                changed = true;
                let outcome = if *is_error == Some(true) {
                    "error"
                } else {
                    "result"
                };
                format!("[Imported tool {outcome}: {tool_use_id}]\n{content}")
            }
            ContentBlock::Image { media_type, .. } => {
                changed = true;
                format!("[Imported image: {media_type}]")
            }
            ContentBlock::Video { media_type, .. } => {
                changed = true;
                format!("[Imported video: {media_type}]")
            }
        };

        let text = if truncate_blocks {
            let original_len = text.len();
            let truncated = truncate_import_text(text, IMPORT_BLOCK_MAX_TEXT_BYTES);
            changed |= truncated.len() < original_len;
            truncated
        } else {
            text
        };
        if !text.trim().is_empty() {
            parts.push(text);
        }
    }

    let combined = parts.join("\n\n");
    if truncate_blocks {
        let original_len = combined.len();
        let combined = truncate_import_text(combined, IMPORT_BLOCK_MAX_TEXT_BYTES);
        changed |= combined.len() < original_len;
        (combined, changed)
    } else {
        (combined, changed)
    }
}

pub(super) fn normalize_imported_history(session: &mut Session, apply_limits: bool) -> bool {
    let original_count = session.messages.len();
    let mut changed = false;
    let mut normalized = Vec::with_capacity(original_count);

    for mut message in std::mem::take(&mut session.messages) {
        let (text, message_changed) = imported_message_text(&message.content, apply_limits);
        changed |= message_changed;
        if text.trim().is_empty() {
            changed = true;
            continue;
        }
        message.content = vec![ContentBlock::Text {
            text,
            cache_control: None,
        }]
        .into();
        normalized.push(message);
    }

    if apply_limits {
        let normalized_count = normalized.len();
        let mut kept_reversed = Vec::new();
        let mut kept_bytes = 0usize;
        for message in normalized.into_iter().rev() {
            let message_bytes = message
                .content
                .iter()
                .map(|block| match block {
                    ContentBlock::Text { text, .. } => text.len(),
                    _ => 0,
                })
                .sum::<usize>();
            if kept_reversed.len() >= IMPORT_HISTORY_MAX_MESSAGES
                || (!kept_reversed.is_empty()
                    && kept_bytes.saturating_add(message_bytes) > IMPORT_HISTORY_MAX_TEXT_BYTES)
            {
                break;
            }
            kept_bytes = kept_bytes.saturating_add(message_bytes);
            kept_reversed.push(message);
        }
        kept_reversed.reverse();
        let omitted = normalized_count.saturating_sub(kept_reversed.len());
        if omitted > 0 {
            changed = true;
            kept_reversed.insert(
                0,
                StoredMessage {
                    id: crate::id::new_id("message"),
                    role: Role::User,
                    content: vec![ContentBlock::Text {
                        text: format!(
                            "[Imported session: {omitted} older messages were omitted for a fast, provider-safe resume. Use session_search to inspect earlier external history.]"
                        ),
                        cache_control: None,
                    }].into(),
                    display_role: None,
                    timestamp: None,
                    tool_duration_ms: None,
                    token_usage: None,
                },
            );
        }
        session.replace_messages(kept_reversed);
    } else {
        session.replace_messages(normalized);
    }

    changed || session.messages.len() != original_count
}

pub(super) fn append_text_message(
    session: &mut Session,
    role: Role,
    text: String,
    timestamp: Option<DateTime<Utc>>,
) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    session.append_stored_message(StoredMessage {
        id: crate::id::new_id("msg"),
        role,
        content: vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp,
        tool_duration_ms: None,
        token_usage: None,
    });
}

pub(super) fn finalize_imported_session(
    session: Session,
    created_at: DateTime<Utc>,
    updated_at: Option<DateTime<Utc>>,
) -> Result<Session> {
    finalize_imported_session_with_omissions(session, created_at, updated_at, 0)
}

pub(super) fn finalize_imported_session_with_omissions(
    mut session: Session,
    created_at: DateTime<Utc>,
    updated_at: Option<DateTime<Utc>>,
    omitted: usize,
) -> Result<Session> {
    // Imported history is capped, so even a longer source can lack local turns.
    // Only live takeover refreshes a staged native session after the final flush.
    if crate::session::session_path(&session.id)?.try_exists()? {
        let existing = Session::load(&session.id)?;
        if session.id.starts_with("imported_") || existing.messages.len() > session.messages.len() {
            return Ok(existing);
        }
    }

    let original_messages = session.messages.len().saturating_add(omitted);
    session.created_at = created_at;
    session.updated_at = updated_at.unwrap_or(created_at);
    session.last_active_at = updated_at.or(Some(created_at));
    session.status = SessionStatus::Closed;
    normalize_imported_history(&mut session, true);
    if omitted > 0 {
        let mut messages = std::mem::take(&mut session.messages);
        messages.insert(0, StoredMessage {
            id: crate::id::new_id("message"),
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: format!("[Imported session: {omitted} older messages were omitted for a fast, provider-safe resume. Use session_search to inspect earlier external history.]"),
                cache_control: None,
            }].into(),
            display_role: None, timestamp: None, tool_duration_ms: None, token_usage: None,
        });
        session.replace_messages(messages);
    }
    session.save()?;
    crate::logging::info(&format!(
        "Imported session prepared: source_messages={original_messages} kept_messages={}",
        session.messages.len()
    ));
    Ok(session)
}
