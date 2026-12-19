// Purpose: Discover Cursor conversations and derive their working directory, opening text and tail preview.
// Invariants: Exclude subagent logs and skip a partial head line when starting from a bounded tail.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// └── crates/jcode-tui/src/tui/session_picker/preview_load.rs
use super::*;

pub(super) fn load_external_cursor_sessions(scan_limit: usize) -> Vec<SessionInfo> {
    let Ok(root) = crate::storage::user_home_path(".cursor/projects") else {
        return Vec::new();
    };
    if !root.exists() {
        return Vec::new();
    }

    let paths = collect_recent_files_recursive(&root, "jsonl", scan_limit);
    parallel_map(paths, |path| load_cursor_session_stub(&path).ok().flatten())
        .into_iter()
        .flatten()
        .collect()
}

pub(in super::super) fn load_cursor_external_preview(path: &Path) -> Option<ExternalPreview> {
    // Only parse the tail of the transcript like the other external CLIs: the
    // preview shows the last ~20 messages, so reparsing large transcripts on
    // every selection change would make picker navigation lag.
    let (text, truncated) = read_file_tail_text(path, EXTERNAL_PREVIEW_TAIL_BYTES)?;
    let mut out = ExternalPreview::new();
    let skip = usize::from(truncated);
    for line in text.lines().skip(skip) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let role = match value
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
        {
            "user" | "human" => "user",
            "assistant" | "model" => "assistant",
            _ => continue,
        };
        let content = value
            .get("message")
            .and_then(|message| message.get("content"))
            .or_else(|| value.get("content"))
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let text = crate::import::extract_external_text_from_json_value(&content, false);
        push_preview_message(&mut out.messages, role, text);
        classify_json_into(&mut out.search, &content, message_role_source(role));
    }
    out.non_empty()
}

fn load_cursor_session_stub(path: &Path) -> Result<Option<SessionInfo>> {
    // Cursor nests subagent runs under `agent-transcripts/<parent>/subagents/`.
    // Those are not independently resumable, so skip them in the resume list.
    if crate::import::is_cursor_subagent_transcript(path) {
        return Ok(None);
    }
    // Cursor transcripts have no header line: the session id is the file stem
    // (a UUID) and metadata is enriched from the path / file mtime.
    let session_id = crate::import::cursor_session_id_from_path(path);
    if session_id.is_empty() {
        return Ok(None);
    }

    // A transcript counts as resumable only if it has at least one visible
    // user/assistant message; otherwise skip it (mirrors the other CLIs).
    let mut first_user_text: Option<String> = None;
    let mut has_message = false;
    let file = File::open(path)?;
    for line in BufReader::new(file).lines().map_while(|line| line.ok()) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let role = match value
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
        {
            "user" | "human" => "user",
            "assistant" | "model" => "assistant",
            _ => continue,
        };
        let content = value
            .get("message")
            .and_then(|message| message.get("content"))
            .or_else(|| value.get("content"))
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let text = crate::import::extract_external_text_from_json_value(&content, false);
        if text.trim().is_empty() {
            continue;
        }
        has_message = true;
        if first_user_text.is_none() && role == "user" {
            first_user_text = Some(text);
        }
    }
    if !has_message {
        return Ok(None);
    }

    let last_message_time = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .map(chrono::DateTime::<chrono::Utc>::from)
        .unwrap_or_else(|_| chrono::Utc::now());
    let created_at = last_message_time;
    let working_dir = crate::import::cursor_cwd_from_transcript_path(path);
    let short_name = working_dir
        .as_deref()
        .and_then(|dir| Path::new(dir).file_name())
        .and_then(|name| name.to_str())
        .map(|name| name.to_string())
        .unwrap_or_else(|| format!("cursor {}", jcode_core::util::truncate_str(&session_id, 8)));
    let title = first_user_text
        .as_deref()
        .map(|text| truncate_title_text(text, 72))
        .unwrap_or_else(|| {
            format!(
                "Cursor session {}",
                jcode_core::util::truncate_str(&session_id, 8)
            )
        });
    let search_index = build_search_index(
        &format!("cursor:{session_id}"),
        &short_name,
        &title,
        working_dir.as_deref(),
        None,
        &[],
    );

    Ok(Some(SessionInfo {
        id: format!("cursor:{session_id}"),
        parent_id: None,
        short_name,
        icon: "▮".to_string(),
        title,
        message_count: 0,
        user_message_count: 0,
        assistant_message_count: 0,
        created_at,
        last_message_time,
        last_active_at: Some(last_message_time),
        working_dir,
        model: None,
        provider_key: Some("cursor".to_string()),
        is_canary: false,
        is_debug: false,
        saved: false,
        save_label: None,
        status: SessionStatus::Closed,
        needs_catchup: false,
        estimated_tokens: 0,
        first_user_prompt: first_user_text,
        messages_preview: Vec::new(),
        search_index,
        server_name: None,
        server_icon: None,
        source: SessionSource::Cursor,
        resume_target: ResumeTarget::CursorSession {
            session_id,
            session_path: path.to_string_lossy().to_string(),
        },
        external_path: Some(path.to_string_lossy().to_string()),
        user_intention: None,
        todo_statuses: Vec::new(),
    }))
}
