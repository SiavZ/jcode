// Purpose: Replay snapshot metadata and journal deltas into session rows, bounded previews and crash recovery groups.
// Invariants: Stop at a malformed journal record, preserve omitted saved flags and exclude recovered parents from the latest crash window.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message/rendered.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/messages.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/projection_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// └── crates/jcode-tui/src/tui/session_picker/selection.rs
use super::*;

fn classify_session_source(
    id: &str,
    provider_key: Option<&str>,
    model: Option<&str>,
) -> SessionSource {
    if id.starts_with("imported_cc_") {
        return SessionSource::ClaudeCode;
    }

    let provider_key = provider_key.unwrap_or_default().to_ascii_lowercase();
    let model = model.unwrap_or_default().to_ascii_lowercase();

    if provider_key == "pi" || provider_key.starts_with("pi-") {
        return SessionSource::Pi;
    }
    if provider_key == "opencode"
        || provider_key == "opencode-go"
        || provider_key.contains("opencode")
    {
        return SessionSource::OpenCode;
    }
    if provider_key.contains("codex") || model.contains("codex") || model.contains("openai-codex") {
        return SessionSource::Codex;
    }
    if provider_key == "cursor" || provider_key == "cursor-agent" {
        return SessionSource::Cursor;
    }

    SessionSource::Jcode
}

#[derive(Deserialize)]
pub(super) struct SessionSummary {
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    custom_title: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    last_active_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub(super) messages: SessionMessageSummaryData,
    #[serde(default)]
    working_dir: Option<String>,
    #[serde(default)]
    short_name: Option<String>,
    #[serde(default)]
    provider_key: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    is_canary: bool,
    #[serde(default)]
    is_debug: bool,
    #[serde(default)]
    saved: bool,
    #[serde(default)]
    save_label: Option<String>,
    #[serde(default)]
    status: SessionStatus,
    #[serde(default)]
    runtime: Option<String>,
}

#[derive(Deserialize)]
struct SessionJournalSummaryMeta {
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    custom_title: Option<String>,
    updated_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    working_dir: Option<String>,
    #[serde(default)]
    short_name: Option<String>,
    #[serde(default)]
    provider_key: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    is_canary: bool,
    #[serde(default)]
    is_debug: bool,
    #[serde(default)]
    saved: Option<bool>,
    #[serde(default)]
    save_label: Option<String>,
    #[serde(default)]
    status: SessionStatus,
    #[serde(default)]
    last_active_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    runtime: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct SessionJournalSummaryEntry {
    meta: SessionJournalSummaryMeta,
    #[serde(default)]
    pub(super) append_messages: SessionMessageSummaryData,
}

pub(super) fn load_session_summary(path: &Path) -> Result<SessionSummary> {
    let bytes = std::fs::read(path)?;
    let mut summary: SessionSummary = serde_json::from_slice(&bytes)?;

    let journal_path = session::session_journal_path_from_snapshot(path);
    if journal_path.exists() {
        let file = File::open(&journal_path)?;
        let reader = BufReader::new(file);
        for (line_idx, line) in reader.lines().enumerate() {
            let line = line?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }

            match serde_json::from_str::<SessionJournalSummaryEntry>(trimmed) {
                Ok(entry) => {
                    summary.parent_id = entry.meta.parent_id;
                    summary.title = entry.meta.title;
                    summary.custom_title = entry.meta.custom_title;
                    summary.updated_at = entry.meta.updated_at;
                    summary.last_active_at = entry.meta.last_active_at;
                    summary.working_dir = entry.meta.working_dir;
                    summary.short_name = entry.meta.short_name;
                    summary.provider_key = entry.meta.provider_key;
                    summary.model = entry.meta.model;
                    summary.is_canary = entry.meta.is_canary;
                    summary.is_debug = entry.meta.is_debug;
                    if let Some(saved) = entry.meta.saved {
                        summary.saved = saved;
                    }
                    summary.save_label = entry.meta.save_label;
                    summary.status = entry.meta.status;
                    if entry.meta.runtime.is_some() {
                        summary.runtime = entry.meta.runtime;
                    }
                    summary.messages.merge(entry.append_messages);
                }
                Err(err) => {
                    crate::logging::warn(&format!(
                        "Session picker journal parse failed at {} line {}: {}",
                        journal_path.display(),
                        line_idx + 1,
                        err
                    ));
                    break;
                }
            }
        }
    }

    Ok(summary)
}

pub(in super::super) fn build_messages_preview(session: &Session) -> Vec<PreviewMessage> {
    build_messages_preview_with_offset(session).0
}

/// Trailing preview messages plus the number of user prompts dropped from the
/// head, so the preview can number prompts globally like the live chat.
pub(in super::super) fn build_messages_preview_with_offset(
    session: &Session,
) -> (Vec<PreviewMessage>, usize) {
    let rendered = session::render_messages(session);
    let skip = rendered.len().saturating_sub(PREVIEW_MESSAGE_LIMIT);
    // Long tool runs must not push the user's own prompts out of the preview.
    // Before the trailing window keep only (the newest) human prompts.
    let is_prompt =
        |msg: &session::RenderedMessage| msg.role == "user" && !msg.content.trim().is_empty();
    let older: Vec<usize> = (0..skip).filter(|&i| is_prompt(&rendered[i])).collect();
    let kept_from = older.len().saturating_sub(PREVIEW_MESSAGE_LIMIT);
    let hidden_prompts = kept_from;
    let keep: HashSet<usize> = older[kept_from..].iter().copied().collect();
    let preview = rendered
        .into_iter()
        .enumerate()
        .filter(|(i, _)| *i >= skip || keep.contains(i))
        .map(|(_, msg)| msg)
        .map(crate::tui::DisplayMessage::from_rendered_message)
        .map(|msg| PreviewMessage {
            role: msg.role,
            content: msg.content,
            tool_calls: msg.tool_calls,
            tool_data: msg.tool_data,
            duration_secs: msg.duration_secs,
            title: msg.title,
            timestamp: None,
        })
        .collect();
    (preview, hidden_prompts)
}

pub(in super::super) fn crashed_sessions_from_all_sessions(
    sessions: &[SessionInfo],
) -> Option<CrashedSessionsInfo> {
    let recovered_parents: HashSet<&str> = sessions
        .iter()
        .filter(|s| s.id.starts_with("session_recovery_"))
        .filter_map(|s| s.parent_id.as_deref())
        .collect();

    let mut crashed: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|s| matches!(s.status, SessionStatus::Crashed { .. }))
        .filter(|s| !recovered_parents.contains(s.id.as_str()))
        .collect();
    if crashed.is_empty() {
        return None;
    }

    let total_unrecovered_crashed = crashed.len();
    let crash_timestamp =
        |session: &SessionInfo| session.last_active_at.unwrap_or(session.last_message_time);
    let most_recent = crashed
        .iter()
        .map(|session| crash_timestamp(session))
        .max()?;
    let crash_window = chrono::Duration::seconds(60);
    crashed.retain(|s| {
        let delta = most_recent.signed_duration_since(crash_timestamp(s));
        delta >= chrono::Duration::zero() && delta <= crash_window
    });
    if crashed.is_empty() {
        return None;
    }

    crashed.sort_by(|a, b| b.last_message_time.cmp(&a.last_message_time));

    Some(CrashedSessionsInfo {
        session_ids: crashed.iter().map(|s| s.id.clone()).collect(),
        display_names: crashed.iter().map(|s| s.short_name.clone()).collect(),
        most_recent_crash: most_recent,
        omitted_crashed_count: total_unrecovered_crashed.saturating_sub(crashed.len()),
    })
}

/// Parse a single jcode session snapshot (+ journal) into a [`SessionInfo`],
/// returning `None` for empty/imported sessions or read/parse errors. Pulled out
/// of `load_sessions` so the summary pass can run across a scoped thread pool.
pub(super) fn parse_jcode_session_info(
    sessions_dir: &Path,
    stem: &str,
    catchup_seen: &crate::catchup::CatchupSeenSnapshot,
) -> Option<SessionInfo> {
    // Imported stems are filtered out by `collect_recent_session_candidates`, but
    // keep the cheap defensive check so this helper is safe to call directly.
    if stem.starts_with("imported_cc_")
        || stem.starts_with("imported_codex_")
        || stem.starts_with("imported_pi_")
        || stem.starts_with("imported_opencode_")
        || stem.starts_with("imported_cursor_")
    {
        return None;
    }

    let path = sessions_dir.join(format!("{stem}.json"));
    let session = load_session_summary(&path).ok()?;

    let visible_message_count = session.messages.visible_message_count;
    if visible_message_count == 0 {
        return None;
    }

    let short_name = session
        .short_name
        .clone()
        .or_else(|| extract_session_name(stem).map(|s| s.to_string()))
        .unwrap_or_else(|| stem.to_string());
    let icon = session_icon(&short_name);

    let user_message_count = session.messages.user_message_count;
    let assistant_message_count = session.messages.assistant_message_count;
    let estimated_tokens = session.messages.estimated_tokens;

    let status = session.status.clone();
    let needs_catchup = catchup_seen.needs_catchup(stem, session.updated_at, &status);
    let source = classify_session_source(
        stem,
        session.provider_key.as_deref(),
        session.model.as_deref(),
    );

    let todo_summary = crate::todo::load_session_todo_summary(stem);
    let title = session
        .custom_title
        .or_else(|| {
            todo_summary
                .title
                .map(|title| truncate_title_text(&title, 72))
        })
        .or(session.title)
        .unwrap_or_else(|| short_name.clone());
    let mut search_index = build_search_index_from_summary(
        stem,
        &short_name,
        &title,
        session.working_dir.as_deref(),
        session.save_label.as_deref(),
        &{
            let mut text = String::new();
            session.messages.search_text.render(&mut text);
            text
        },
    );
    if let Some(intention) = todo_summary.user_intention.as_deref() {
        search_index.push(' ');
        search_index.push_str(&intention.to_lowercase());
    }

    Some(SessionInfo {
        id: stem.to_string(),
        parent_id: session.parent_id,
        short_name,
        icon: icon.to_string(),
        title,
        message_count: visible_message_count,
        user_message_count,
        assistant_message_count,
        created_at: session.created_at,
        // Newest message, falling back to the save time for old snapshots
        // whose messages predate per-message timestamps (or empty sessions).
        last_message_time: session
            .messages
            .last_message_at
            .unwrap_or(session.updated_at),
        last_active_at: session.last_active_at,
        working_dir: session.working_dir,
        model: session.model,
        provider_key: session.provider_key,
        is_canary: session.is_canary,
        is_debug: session.is_debug,
        saved: session.saved,
        save_label: session.save_label,
        status,
        needs_catchup,
        estimated_tokens,
        first_user_prompt: session.messages.first_user_prompt,
        user_intention: todo_summary.user_intention,
        messages_preview: Vec::new(),
        search_index,
        server_name: session.runtime,
        server_icon: None,
        source,
        resume_target: ResumeTarget::JcodeSession {
            session_id: stem.to_string(),
        },
        external_path: None,
        todo_statuses: todo_summary.todo_statuses,
    })
}
