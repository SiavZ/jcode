// Purpose: Build OpenCode rows from SQLite and dispatch selected previews to database or legacy storage.
// Invariants: Prefer database IDs when combining stores and keep each preview scoped to the requested session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/retention.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// └── crates/jcode-tui/src/tui/session_picker/preview_load.rs
use super::*;

pub(super) fn load_external_opencode_sessions(scan_limit: usize) -> Vec<SessionInfo> {
    // OpenCode 1.17+ stores sessions in SQLite; older installs use JSON files.
    // Read both, preferring the database when a session id appears in both.
    let mut sessions = load_opencode_db_sessions(scan_limit);
    let seen: std::collections::HashSet<String> =
        sessions.iter().map(|session| session.id.clone()).collect();
    sessions.extend(
        load_legacy_opencode_sessions(scan_limit)
            .into_iter()
            .filter(|session| !seen.contains(&session.id)),
    );
    sessions
}

fn load_opencode_db_sessions(scan_limit: usize) -> Vec<SessionInfo> {
    let Some(db) = crate::opencode_db::existing_db_path() else {
        return Vec::new();
    };
    match crate::opencode_db::list_sessions(&db, scan_limit) {
        Ok(rows) => rows
            .into_iter()
            .map(|row| opencode_db_session_info(&db, row, Vec::new()))
            .collect(),
        Err(err) => {
            crate::logging::warn(&format!(
                "Failed to read OpenCode sessions from {}: {err}",
                db.display()
            ));
            Vec::new()
        }
    }
}

fn opencode_db_session_info(
    db: &Path,
    row: crate::opencode_db::OpenCodeDbSession,
    preview: Vec<PreviewMessage>,
) -> SessionInfo {
    let session_id = row.id;
    let short_name = format!(
        "opencode {}",
        jcode_core::util::truncate_str(&session_id, 8)
    );
    let title = row
        .title
        .as_deref()
        .map(|s| truncate_title_text(s, 72))
        .unwrap_or_else(|| {
            format!(
                "OpenCode session {}",
                jcode_core::util::truncate_str(&session_id, 8)
            )
        });
    let search_index = build_search_index(
        &format!("opencode:{session_id}"),
        &short_name,
        &title,
        row.directory.as_deref(),
        None,
        &preview,
    );
    let first_user_prompt = preview
        .iter()
        .find(|msg| msg.role == "user" && !msg.content.trim().is_empty())
        .map(|msg| msg.content.clone());
    let db_path = db.to_string_lossy().to_string();
    SessionInfo {
        todo_statuses: Vec::new(),
        id: format!("opencode:{session_id}"),
        parent_id: None,
        short_name,
        icon: "◌".to_string(),
        title,
        message_count: row.message_count,
        user_message_count: 0,
        assistant_message_count: 0,
        created_at: row.created_at,
        last_message_time: row.updated_at,
        last_active_at: Some(row.updated_at),
        working_dir: row.directory,
        model: row.model_id,
        provider_key: Some(row.provider_id.unwrap_or_else(|| "opencode".to_string())),
        is_canary: false,
        is_debug: false,
        saved: false,
        save_label: None,
        status: SessionStatus::Closed,
        needs_catchup: false,
        estimated_tokens: 0,
        first_user_prompt,
        messages_preview: preview,
        search_index,
        server_name: None,
        server_icon: None,
        source: SessionSource::OpenCode,
        user_intention: None,
        resume_target: ResumeTarget::OpenCodeSession {
            session_id,
            session_path: db_path.clone(),
        },
        external_path: Some(db_path),
    }
}

pub(super) fn load_opencode_db_preview(db: &Path, session_id: &str) -> Option<Vec<PreviewMessage>> {
    let messages = crate::opencode_db::load_preview_messages(db, session_id).ok()?;
    let mut preview = Vec::new();
    for msg in messages {
        push_preview_message(&mut preview, &msg.role, msg.text);
    }
    Some(preview)
}

#[cfg(test)]
pub(in super::super) fn load_opencode_preview_from_path(
    path: &Path,
    session_id: &str,
) -> Option<Vec<PreviewMessage>> {
    load_opencode_external_preview(path, session_id).map(|preview| preview.messages)
}

pub(in super::super) fn load_opencode_external_preview(
    path: &Path,
    session_id: &str,
) -> Option<ExternalPreview> {
    if crate::opencode_db::is_db_path(path) {
        let messages = load_opencode_db_preview(path, session_id)?;
        let mut search = SourceBuckets::default();
        for message in &messages {
            search.push(
                message_role_source(&message.role),
                &message.content,
                SEARCH_CONTENT_BUDGET_BYTES,
            );
        }
        return Some(ExternalPreview { messages, search });
    }
    let (session, search) = load_opencode_session_info(path).ok().flatten()?;
    Some(ExternalPreview {
        messages: session.messages_preview,
        search,
    })
}
