// Purpose: Reconcile legacy session JSON with SQLite IDs and read message parts for classified previews.
// Invariants: Bound reconciliation batches and retain separate search evidence for non-display tool parts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
//! OpenCode session metadata loading.

use super::*;

pub(super) fn load_opencode_session_info(
    path: &Path,
) -> Result<Option<(SessionInfo, SourceBuckets)>> {
    let value: serde_json::Value = serde_json::from_reader(File::open(path)?)?;
    let session_id = value
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if session_id.is_empty() {
        return Ok(None);
    }

    let created_at = value
        .get("time")
        .and_then(|time| time.get("created"))
        .and_then(|v| v.as_i64())
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .unwrap_or_else(chrono::Utc::now);
    let last_message_time = value
        .get("time")
        .and_then(|time| time.get("updated"))
        .and_then(|v| v.as_i64())
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .unwrap_or(created_at);
    let working_dir = value
        .get("directory")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let title = value
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| truncate_title_text(s, 72))
        .unwrap_or_else(|| {
            format!(
                "OpenCode session {}",
                jcode_core::util::truncate_str(&session_id, 8)
            )
        });

    let messages_root = crate::storage::user_home_path(format!(
        ".local/share/opencode/storage/message/{}",
        session_id
    ))?;
    let parts_base = crate::storage::user_home_path(".local/share/opencode/storage/part")?;
    let mut preview = Vec::new();
    let mut search = SourceBuckets::default();
    let mut user_message_count = 0usize;
    let mut assistant_message_count = 0usize;
    let mut provider_key: Option<String> = Some("opencode".to_string());
    let mut model: Option<String> = None;

    if messages_root.exists() {
        for msg_path in collect_files_recursive(&messages_root, "json") {
            let Ok(msg_value) =
                serde_json::from_reader::<_, serde_json::Value>(File::open(&msg_path)?)
            else {
                continue;
            };
            let role = msg_value
                .get("role")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            // Modern OpenCode (Go storage) stores body text in part files keyed
            // by message id; fall back to the legacy inline summary.
            if let Some(id) = msg_value.get("id").and_then(|v| v.as_str()) {
                classify_opencode_parts(&mut search, &parts_base, id, message_role_source(role));
            }
            let text = msg_value
                .get("id")
                .and_then(|v| v.as_str())
                .map(|id| extract_opencode_part_preview(&parts_base, id))
                .filter(|text| !text.trim().is_empty())
                .or_else(|| msg_value.get("summary").map(extract_text_from_value))
                .unwrap_or_default();
            match role {
                "user" => user_message_count += 1,
                "assistant" => assistant_message_count += 1,
                _ => {}
            }
            if model.is_none() {
                model = msg_value
                    .get("modelID")
                    .or_else(|| msg_value.get("model").and_then(|m| m.get("modelID")))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
            if provider_key.is_none() {
                provider_key = msg_value
                    .get("providerID")
                    .or_else(|| msg_value.get("model").and_then(|m| m.get("providerID")))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
            push_preview_message(&mut preview, role, text);
        }
    }

    let message_count = user_message_count + assistant_message_count;
    if message_count == 0 {
        return Ok(None);
    }

    let short_name = format!(
        "opencode {}",
        jcode_core::util::truncate_str(&session_id, 8)
    );
    if search.is_empty() {
        for msg in &preview {
            search.push(
                message_role_source(&msg.role),
                &msg.content,
                SEARCH_CONTENT_BUDGET_BYTES,
            );
        }
    }
    let search_index = build_classified_search_index(
        &format!("opencode:{session_id}"),
        &short_name,
        &title,
        working_dir.as_deref(),
        None,
        &search,
    );
    let first_user_prompt = preview
        .iter()
        .find(|msg| msg.role == "user" && !msg.content.trim().is_empty())
        .map(|msg| msg.content.clone());

    let session = SessionInfo {
        id: format!("opencode:{session_id}"),
        parent_id: None,
        short_name,
        icon: "◌".to_string(),
        title,
        message_count,
        user_message_count,
        assistant_message_count,
        created_at,
        last_message_time,
        last_active_at: Some(last_message_time),
        working_dir,
        model,
        provider_key,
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
        resume_target: ResumeTarget::OpenCodeSession {
            session_id,
            session_path: path.to_string_lossy().to_string(),
        },
        external_path: Some(path.to_string_lossy().to_string()),
        user_intention: None,
        todo_statuses: Vec::new(),
    };
    Ok(Some((session, search)))
}

pub(super) fn load_legacy_opencode_sessions(scan_limit: usize) -> Vec<SessionInfo> {
    let Ok(root) = crate::storage::user_home_path(".local/share/opencode/storage/session") else {
        return Vec::new();
    };
    let db = crate::opencode_db::existing_db_path();
    let mut sessions = Vec::new();
    for paths in collect_files_recursive(&root, "json").chunks(500) {
        let mut batch: Vec<_> = paths
            .iter()
            .filter_map(|path| match load_opencode_session_stub(path) {
                Ok(session) => session,
                Err(_) => {
                    crate::logging::debug("OpenCode session metadata unavailable");
                    None
                }
            })
            .collect();
        if let Some(db) = &db {
            let ids: Vec<_> = batch
                .iter()
                .filter_map(|session| session.id.strip_prefix("opencode:").map(str::to_owned))
                .collect();
            match crate::opencode_db::session_ids_present(db, &ids) {
                Ok(present) => batch.retain(|session| {
                    !present.contains(session.id.strip_prefix("opencode:").unwrap_or(&session.id))
                }),
                Err(error) => {
                    crate::logging::warn(&format!("Cannot reconcile OpenCode JSON IDs: {error}"))
                }
            }
        }
        sessions.extend(batch);
        sessions.sort_by(|a, b| {
            b.last_message_time
                .cmp(&a.last_message_time)
                .then_with(|| a.id.cmp(&b.id))
        });
        sessions.truncate(scan_limit);
    }
    sessions
}

/// Classifies every OpenCode part, including tool and reasoning parts the
/// preview omits, at the weight of its own block type.
fn classify_opencode_parts(
    search: &mut SourceBuckets,
    parts_base: &Path,
    message_id: &str,
    role: Source,
) {
    let message_parts = parts_base.join(message_id);
    if !message_parts.exists() {
        return;
    }
    for part_path in collect_files_recursive(&message_parts, "json") {
        let Ok(file) = std::fs::File::open(&part_path) else {
            continue;
        };
        let Ok(part) = serde_json::from_reader::<_, serde_json::Value>(file) else {
            continue;
        };
        let source = match part.get("type").and_then(|v| v.as_str()) {
            Some("text") => role,
            Some("tool") => Source::ToolInput,
            _ => Source::Other,
        };
        classify_json_into(search, &part, source);
    }
}

/// Extract message body text from OpenCode part files for the session-picker
/// preview. Modern OpenCode (Go storage) stores message bodies in
/// `storage/part/<messageID>/*.json`; only plain `text` parts are used for the
/// lightweight preview.
fn extract_opencode_part_preview(parts_base: &Path, message_id: &str) -> String {
    let message_parts = parts_base.join(message_id);
    if !message_parts.exists() {
        return String::new();
    }
    let mut out: Vec<String> = Vec::new();
    for part_path in collect_files_recursive(&message_parts, "json") {
        let Ok(file) = std::fs::File::open(&part_path) else {
            continue;
        };
        let Ok(part) = serde_json::from_reader::<_, serde_json::Value>(file) else {
            continue;
        };
        if part.get("type").and_then(|v| v.as_str()) == Some("text")
            && let Some(text) = part.get("text").and_then(|v| v.as_str())
            && !text.trim().is_empty()
        {
            out.push(text.trim().to_string());
        }
    }
    out.join(" ")
}

fn load_opencode_session_stub(path: &Path) -> Result<Option<SessionInfo>> {
    let value: serde_json::Value = serde_json::from_reader(File::open(path)?)?;
    let session_id = value
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if session_id.is_empty() {
        return Ok(None);
    }

    let created_at = value
        .get("time")
        .and_then(|time| time.get("created"))
        .and_then(|v| v.as_i64())
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .unwrap_or_else(chrono::Utc::now);
    let last_message_time = value
        .get("time")
        .and_then(|time| time.get("updated"))
        .and_then(|v| v.as_i64())
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .unwrap_or(created_at);
    let working_dir = value
        .get("directory")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let short_name = format!(
        "opencode {}",
        jcode_core::util::truncate_str(&session_id, 8)
    );
    let title = value
        .get("title")
        .and_then(|v| v.as_str())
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
        working_dir.as_deref(),
        None,
        &[],
    );

    Ok(Some(SessionInfo {
        id: format!("opencode:{session_id}"),
        parent_id: None,
        short_name,
        icon: "◌".to_string(),
        title,
        message_count: 0,
        user_message_count: 0,
        assistant_message_count: 0,
        created_at,
        last_message_time,
        last_active_at: Some(last_message_time),
        working_dir,
        model: None,
        provider_key: Some("opencode".to_string()),
        is_canary: false,
        is_debug: false,
        saved: false,
        save_label: None,
        status: SessionStatus::Closed,
        needs_catchup: false,
        estimated_tokens: 0,
        first_user_prompt: None,
        messages_preview: Vec::new(),
        search_index,
        server_name: None,
        server_icon: None,
        source: SessionSource::OpenCode,
        resume_target: ResumeTarget::OpenCodeSession {
            session_id,
            session_path: path.to_string_lossy().to_string(),
        },
        external_path: Some(path.to_string_lossy().to_string()),
        user_intention: None,
        todo_statuses: Vec::new(),
    }))
}
