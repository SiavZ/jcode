// Purpose: Decode conversation turns, stream borrowed search parts and prefilter sessions by search terms.
// Invariants: Join parts to the owning session, ignore malformed synthetic data and honor cancellation while visiting rows.
// Outbound module/file tree:
// crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: rusqlite [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-base/src/import_sqlite_budget_tests.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/search_tests.rs
// ├── crates/jcode-base/src/opencode_db/wal_tests.rs
// ├── crates/jcode-base/src/opencode_db_tests.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
use super::*;

/// User/assistant messages of a session in chronological order, with the text
/// of their non-synthetic `text` parts. `limit` keeps only the most recent
/// messages (for cheap previews), still returned oldest-first.
pub fn load_messages(
    path: &Path,
    session_id: &str,
    limit: Option<usize>,
) -> Result<Vec<OpenCodeDbMessage>> {
    load_messages_with(path, session_id, limit, false)
}

/// Visit searchable parts of one session without retaining its history.
/// The callback borrows `(role, kind, JSON)` from SQLite and returns whether
/// to continue. Cancellation is checked before opening and between rows;
/// SQLite's own query/JSON buffers are outside the Rust retention budget.
pub fn visit_search_parts(
    path: &Path,
    session_id: &str,
    cancelled: impl Fn() -> bool,
    mut visit: impl FnMut(&str, &str, &str) -> bool,
) -> Result<()> {
    if cancelled() {
        return Ok(());
    }
    let db = open(path)?;
    let mut statement = db.prepare(
        "SELECT json_extract(m.data, '$.role'), json_extract(p.data, '$.type'), p.data \
         FROM message m JOIN part p ON p.message_id = m.id AND p.session_id = m.session_id \
         WHERE m.session_id = ?1 \
           AND CASE WHEN json_valid(m.data) THEN json_extract(m.data, '$.role') IN ('user','assistant') ELSE 0 END \
           AND CASE WHEN json_valid(p.data) THEN json_extract(p.data, '$.type') IN ('text','reasoning','tool') \
             AND COALESCE(json_extract(p.data, '$.synthetic'), 0) = 0 ELSE 0 END \
         ORDER BY m.time_created, m.id, p.id"
    )?;
    let mut rows = statement.query(params![session_id])?;
    while !cancelled() {
        let Some(row) = rows.next()? else {
            break;
        };
        if !visit(
            row.get_ref(0)?.as_str()?,
            row.get_ref(1)?.as_str()?,
            row.get_ref(2)?.as_str()?,
        ) {
            break;
        }
    }
    Ok(())
}

/// Like [`load_messages`] without a limit, but for session search: with
/// `include_tools` the text also carries `reasoning` parts and `tool` part
/// input and output, exactly like the legacy JSON store's search text.
pub fn load_search_messages(
    path: &Path,
    session_id: &str,
    include_tools: bool,
) -> Result<Vec<OpenCodeDbMessage>> {
    load_messages_with(path, session_id, None, include_tools)
}

fn load_messages_with(
    path: &Path,
    session_id: &str,
    limit: Option<usize>,
    include_tools: bool,
) -> Result<Vec<OpenCodeDbMessage>> {
    let db = open(path)?;
    let limit = limit.map(|n| n.min(i64::MAX as usize) as i64).unwrap_or(-1);
    let mut stmt = db.prepare(
        "SELECT m.id, m.time_created, \
                json_extract(m.data, '$.role'), \
                CASE WHEN json_type(m.data, '$.providerID') = 'text' THEN json_extract(m.data, '$.providerID') END, \
                CASE WHEN json_type(m.data, '$.modelID') = 'text' THEN json_extract(m.data, '$.modelID') END, \
                json_extract(p.data, '$.type'), \
                CASE WHEN json_extract(p.data, '$.type') = 'text' \
                     THEN CASE WHEN json_type(p.data, '$.text') = 'text' THEN json_extract(p.data, '$.text') END ELSE p.data END \
         FROM (SELECT id, time_created, data FROM message \
               WHERE session_id = ?1 \
                 AND CASE WHEN json_valid(data) THEN json_extract(data, '$.role') END \
                     IN ('user', 'assistant') \
               ORDER BY time_created DESC, id DESC LIMIT ?2) m \
         LEFT JOIN part p ON p.message_id = m.id AND p.session_id = ?1 \
              AND CASE WHEN json_valid(p.data) THEN \
                   (json_extract(p.data, '$.type') = 'text' \
                    OR (?3 AND json_extract(p.data, '$.type') IN ('reasoning', 'tool'))) \
                   AND COALESCE(json_extract(p.data, '$.synthetic'), 0) = 0 END \
         ORDER BY m.time_created, m.id, p.id",
    )?;
    let mut rows = stmt.query(params![session_id, limit, include_tools])?;
    let mut messages: Vec<OpenCodeDbMessage> = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let part_type: Option<String> = row.get(5)?;
        let payload: Option<String> = row.get(6)?;
        if messages.last().map(|m| m.id.as_str()) != Some(id.as_str()) {
            messages.push(OpenCodeDbMessage {
                id,
                role: row.get(2)?,
                text: String::new(),
                created_at: ms(row.get(1)?),
                provider_id: row.get(3)?,
                model_id: row.get(4)?,
            });
        }
        let texts = match (part_type.as_deref(), payload) {
            (Some("text"), Some(text)) => vec![text],
            (Some(_), Some(json)) => search_part_texts(&json),
            _ => Vec::new(),
        };
        let Some(message) = messages.last_mut() else {
            continue;
        };
        for text in texts {
            let text = if include_tools {
                text.trim()
            } else {
                text.as_str()
            };
            if text.trim().is_empty() {
                continue;
            }
            if !message.text.is_empty() {
                message.text.push('\n');
            }
            message.text.push_str(text);
        }
    }
    Ok(messages)
}

/// Searchable text of a `reasoning` or `tool` part, mirroring
/// `jcode_import_core::extract_opencode_part_text` for the legacy store.
fn search_part_texts(json: &str) -> Vec<String> {
    let Ok(part) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match part.get("type").and_then(|v| v.as_str()) {
        Some("reasoning") => {
            if let Some(text) = part.get("text").and_then(|v| v.as_str()) {
                out.push(text.to_string());
            }
        }
        Some("tool") => {
            if let Some(state) = part.get("state") {
                if let Some(input) = state.get("input") {
                    out.push(jcode_import_core::extract_external_text_from_json(
                        input, true,
                    ));
                }
                if let Some(output) = state.get("output").and_then(|v| v.as_str()) {
                    out.push(output.to_string());
                }
            }
        }
        _ => {}
    }
    out
}

/// Ids among `session_ids` whose parts could match a search, so only those
/// histories get loaded. A session qualifies when at least `min_term_matches`
/// of `terms` occur somewhere in its searchable parts (a superset of the
/// per-message matcher, which needs the same terms inside one message).
/// SQLite only folds ASCII case. Non-ASCII query terms are assumed present,
/// and parts containing Unicode bypass filtering so Rust's Unicode lowercase
/// matcher can decide. This also covers escaped Unicode in raw tool JSON.
pub fn sessions_matching_terms(
    path: &Path,
    session_ids: &[String],
    terms: &[String],
    min_term_matches: usize,
    include_tools: bool,
) -> Result<std::collections::HashSet<String>> {
    let mut matched = std::collections::HashSet::new();
    if session_ids.is_empty() {
        return Ok(matched);
    }
    let assumed = terms.iter().filter(|t| !t.is_ascii()).count();
    let checked: Vec<String> = terms
        .iter()
        .filter(|t| t.is_ascii())
        .map(|t| t.to_ascii_lowercase())
        .collect();
    let needed = min_term_matches.saturating_sub(assumed);
    if needed == 0 {
        matched.extend(session_ids.iter().cloned());
        return Ok(matched);
    }
    if checked.is_empty() {
        return Ok(matched);
    }
    let field = if include_tools {
        "p.data"
    } else {
        "json_extract(p.data, '$.text')"
    };
    let types = if include_tools {
        "('text', 'reasoning', 'tool')"
    } else {
        "('text')"
    };
    let hits = (0..checked.len())
        .map(|i| format!("MAX(instr(lower({field}), ?{}) > 0)", i + 1))
        .collect::<Vec<_>>()
        .join(" + ");
    let offset = checked.len();
    let ids = (0..session_ids.len())
        .map(|i| format!("?{}", offset + i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT p.session_id, {hits}, \
         MAX(length(CAST({field} AS BLOB)) != length({field}) OR instr({field}, '\\') > 0) \
         FROM part p \
         WHERE p.session_id IN ({ids}) AND CASE WHEN json_valid(p.data) THEN json_extract(p.data, '$.type') END IN {types} \
         GROUP BY p.session_id"
    );
    let db = open(path)?;
    let mut stmt = db.prepare(&sql)?;
    let values: Vec<&dyn rusqlite::ToSql> = checked
        .iter()
        .map(|t| t as &dyn rusqlite::ToSql)
        .chain(session_ids.iter().map(|id| id as &dyn rusqlite::ToSql))
        .collect();
    let mut rows = stmt.query(values.as_slice())?;
    while let Some(row) = rows.next()? {
        let hits = row.get::<_, Option<i64>>(1)?.unwrap_or(0);
        let has_unicode: bool = row.get::<_, Option<bool>>(2)?.unwrap_or(false);
        if has_unicode || hits.max(0) as usize >= needed {
            matched.insert(row.get(0)?);
        }
    }
    Ok(matched)
}
