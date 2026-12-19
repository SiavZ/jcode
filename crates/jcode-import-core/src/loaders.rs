// Purpose: Read Claude message lines and load Codex, Pi and OpenCode histories into the shared external session format.
// Invariants: Respect tool inclusion and source-specific role filters. Prefer OpenCode part files with inline text as the fallback.
// Outbound module/file tree:
// crates/jcode-import-core/src/loaders.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-import-core/src/loaders.rs
// ├── crates/jcode-import-core/src/lib.rs
// └── crates/jcode-import-core/src/lib_tests.rs
use super::{
    ExternalMessageRecord, ExternalSessionRecord, ImportCoreResult, collect_recent_files_recursive,
    extract_external_text_from_json, extract_opencode_part_text, file_modified_datetime,
    parse_rfc3339_json, truncate_str, truncate_title_text,
};
use chrono::{DateTime, Utc};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

pub fn load_claude_external_messages(
    path: &Path,
    include_tools: bool,
) -> Vec<ExternalMessageRecord> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
                return None;
            };
            let entry_type = value.get("type")?.as_str()?;
            if entry_type != "user" && entry_type != "assistant" {
                return None;
            }
            let message = value.get("message")?;
            let role = message
                .get("role")
                .and_then(|v| v.as_str())
                .unwrap_or(entry_type)
                .to_string();
            let text = extract_external_text_from_json(
                message.get("content").unwrap_or(&serde_json::Value::Null),
                include_tools,
            );
            if text.trim().is_empty() {
                return None;
            }
            Some(ExternalMessageRecord {
                role,
                text,
                timestamp: parse_rfc3339_json(value.get("timestamp")),
                id: value
                    .get("uuid")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            })
        })
        .collect()
}

pub fn load_codex_external_session(
    path: &Path,
    include_tools: bool,
) -> ImportCoreResult<Option<ExternalSessionRecord>> {
    let file = File::open(path)?;
    let mut lines = BufReader::new(file).lines();
    let Some(first_line) = lines.next() else {
        return Ok(None);
    };
    let header: serde_json::Value = serde_json::from_str(&first_line?)?;
    let meta = if header.get("type").and_then(|v| v.as_str()) == Some("session_meta") {
        header.get("payload").unwrap_or(&header)
    } else {
        &header
    };
    let Some(session_id) = meta
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|id| !id.is_empty())
    else {
        return Ok(None);
    };
    let created_at = parse_rfc3339_json(meta.get("timestamp"))
        .or_else(|| parse_rfc3339_json(header.get("timestamp")))
        .unwrap_or_else(Utc::now);
    let mut updated_at = file_modified_datetime(path).unwrap_or(created_at);
    let working_dir = meta.get("cwd").and_then(|v| v.as_str()).map(str::to_string);
    let mut messages = Vec::new();
    for line in lines.map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        let line_type = value.get("type").and_then(|v| v.as_str());
        let (role, content_value) = if line_type == Some("message") {
            let Some(role) = value.get("role").and_then(|v| v.as_str()) else {
                continue;
            };
            (
                role,
                value.get("content").unwrap_or(&serde_json::Value::Null),
            )
        } else if line_type == Some("response_item") {
            let Some(payload) = value.get("payload") else {
                continue;
            };
            if payload.get("type").and_then(|v| v.as_str()) != Some("message") {
                continue;
            }
            let Some(role) = payload.get("role").and_then(|v| v.as_str()) else {
                continue;
            };
            (
                role,
                payload.get("content").unwrap_or(&serde_json::Value::Null),
            )
        } else {
            continue;
        };
        if role != "user" && role != "assistant" {
            continue;
        }
        let text = extract_external_text_from_json(content_value, include_tools);
        if text.trim().is_empty() {
            continue;
        }
        let timestamp = parse_rfc3339_json(value.get("timestamp"));
        if let Some(ts) = timestamp {
            updated_at = updated_at.max(ts);
        }
        messages.push(ExternalMessageRecord {
            role: role.to_string(),
            text,
            timestamp,
            id: value.get("id").and_then(|v| v.as_str()).map(str::to_string),
        });
    }
    Ok(Some(ExternalSessionRecord {
        source: "codex",
        session_id: session_id.to_string(),
        short_name: Some(format!("codex {}", truncate_str(session_id, 8))),
        title: Some(format!("Codex session {}", truncate_str(session_id, 8))),
        working_dir,
        provider_key: Some("openai-codex".to_string()),
        model: None,
        created_at,
        updated_at,
        path: path.to_path_buf(),
        messages,
    }))
}

pub fn load_pi_external_session(
    path: &Path,
    include_tools: bool,
) -> ImportCoreResult<Option<ExternalSessionRecord>> {
    let file = File::open(path)?;
    let mut lines = BufReader::new(file).lines();
    let Some(first_line) = lines.next() else {
        return Ok(None);
    };
    let header: serde_json::Value = serde_json::from_str(&first_line?)?;
    if header.get("type").and_then(|v| v.as_str()) != Some("session") {
        return Ok(None);
    }
    let Some(session_id) = header
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|id| !id.is_empty())
    else {
        return Ok(None);
    };
    let created_at = parse_rfc3339_json(header.get("timestamp")).unwrap_or_else(Utc::now);
    let mut updated_at = file_modified_datetime(path).unwrap_or(created_at);
    let working_dir = header
        .get("cwd")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let mut provider_key = Some("pi".to_string());
    let mut model = None;
    let mut messages = Vec::new();
    for line in lines.map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        if let Some(ts) = parse_rfc3339_json(value.get("timestamp")) {
            updated_at = updated_at.max(ts);
        }
        match value.get("type").and_then(|v| v.as_str()) {
            Some("model_change") => {
                provider_key = value
                    .get("provider")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .or(provider_key);
                model = value
                    .get("modelId")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .or(model);
            }
            Some("message") => {
                let Some(message) = value.get("message") else {
                    continue;
                };
                let Some(role @ ("user" | "assistant")) =
                    message.get("role").and_then(|v| v.as_str())
                else {
                    continue;
                };
                let text = extract_external_text_from_json(
                    message.get("content").unwrap_or(&serde_json::Value::Null),
                    include_tools,
                );
                if text.trim().is_empty() {
                    continue;
                }
                messages.push(ExternalMessageRecord {
                    role: role.to_string(),
                    text,
                    timestamp: parse_rfc3339_json(value.get("timestamp")),
                    id: value.get("id").and_then(|v| v.as_str()).map(str::to_string),
                });
            }
            _ => {}
        }
    }
    Ok(Some(ExternalSessionRecord {
        source: "pi",
        session_id: session_id.to_string(),
        short_name: Some(format!("pi {}", truncate_str(session_id, 8))),
        title: Some(format!("Pi session {}", truncate_str(session_id, 8))),
        working_dir,
        provider_key,
        model,
        created_at,
        updated_at,
        path: path.to_path_buf(),
        messages,
    }))
}

pub fn load_opencode_external_session(
    path: &Path,
    messages_base: &Path,
    parts_base: &Path,
    include_tools: bool,
    max_scan_sessions: usize,
) -> ImportCoreResult<Option<ExternalSessionRecord>> {
    let value: serde_json::Value = serde_json::from_reader(File::open(path)?)?;
    let Some(session_id) = value
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|id| !id.is_empty())
    else {
        return Ok(None);
    };
    let created_at = value
        .get("time")
        .and_then(|time| time.get("created"))
        .and_then(|v| v.as_i64())
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .unwrap_or_else(Utc::now);
    let updated_at = value
        .get("time")
        .and_then(|time| time.get("updated"))
        .and_then(|v| v.as_i64())
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .or_else(|| file_modified_datetime(path))
        .unwrap_or(created_at);
    let working_dir = value
        .get("directory")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let title = value
        .get("title")
        .and_then(|v| v.as_str())
        .map(|title| truncate_title_text(title, 72))
        .unwrap_or_else(|| format!("OpenCode session {}", truncate_str(session_id, 8)));
    let mut provider_key = Some("opencode".to_string());
    let mut model = None;
    let mut messages = Vec::new();
    let messages_root = messages_base.join(session_id);
    if messages_root.exists() {
        for msg_path in collect_recent_files_recursive(&messages_root, "json", max_scan_sessions) {
            let Ok(msg_value) =
                serde_json::from_reader::<_, serde_json::Value>(File::open(&msg_path)?)
            else {
                continue;
            };
            let Some(role @ ("user" | "assistant")) =
                msg_value.get("role").and_then(|v| v.as_str())
            else {
                continue;
            };
            if model.is_none() {
                model = msg_value
                    .get("modelID")
                    .or_else(|| msg_value.get("model").and_then(|m| m.get("modelID")))
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
            }
            provider_key = msg_value
                .get("providerID")
                .or_else(|| msg_value.get("model").and_then(|m| m.get("providerID")))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .or(provider_key);
            let message_id = msg_value
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            // Modern OpenCode stores body text in part files keyed by message id.
            // Fall back to legacy inline content/summary for older stores.
            let text = message_id
                .as_deref()
                .map(|id| extract_opencode_part_text(parts_base, id, include_tools))
                .filter(|text| !text.trim().is_empty())
                .or_else(|| {
                    msg_value
                        .get("content")
                        .or_else(|| msg_value.get("summary"))
                        .map(|value| extract_external_text_from_json(value, include_tools))
                });
            let Some(text) = text else { continue };
            if text.trim().is_empty() {
                continue;
            }
            messages.push(ExternalMessageRecord {
                role: role.to_string(),
                text,
                timestamp: None,
                id: message_id,
            });
        }
    }
    Ok(Some(ExternalSessionRecord {
        source: "opencode",
        session_id: session_id.to_string(),
        short_name: Some(format!("opencode {}", truncate_str(session_id, 8))),
        title: Some(title),
        working_dir,
        provider_key,
        model,
        created_at,
        updated_at,
        path: path.to_path_buf(),
        messages,
    }))
}
