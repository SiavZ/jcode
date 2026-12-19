// Purpose: Retain recent OpenCode preview and import messages while scanning borrowed part text.
// Invariants: Apply budgets to usable history, count omitted turns and preserve oldest available model metadata for import.
// Outbound module/file tree:
// crates/jcode-base/src/opencode_db/retention.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── external: anyhow [runtime]
// ├── external: rusqlite [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/opencode_db/retention.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/import_sqlite_budget_tests.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/search_tests.rs
// ├── crates/jcode-base/src/opencode_db_tests.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
use super::*;

/// Retain up to 40 recent preview turns, with 128 KiB of body text overall
/// and 16 KiB per turn. The SQL limit avoids scanning older history.
pub fn load_preview_messages(path: &Path, session_id: &str) -> Result<Vec<OpenCodeDbMessage>> {
    Ok(load_retained_messages(path, session_id, 40, 128 * 1024, 16 * 1024, Some(40))?.messages)
}

/// Retain only a provider-safe tail while borrowing each SQLite text payload.
/// Each scan extracts JSON once; neither a whole part nor the full history is
/// copied into Rust. Older turns are scanned for exact omission diagnostics and
/// the original oldest-first metadata fallback. SQLite's internal JSON buffers
/// and total database RSS are not bounded by the Rust retention budget.
pub(crate) fn load_import_messages(
    path: &Path,
    session_id: &str,
    max_messages: usize,
    max_bytes: usize,
    max_block_bytes: usize,
) -> Result<ImportMessages> {
    load_retained_messages(
        path,
        session_id,
        max_messages,
        max_bytes,
        max_block_bytes,
        None,
    )
}

fn load_retained_messages(
    path: &Path,
    session_id: &str,
    max_messages: usize,
    max_bytes: usize,
    max_block_bytes: usize,
    scan_limit: Option<usize>,
) -> Result<ImportMessages> {
    anyhow::ensure!(
        max_messages > 0 && max_block_bytes >= 128 && max_block_bytes <= max_bytes,
        "Invalid OpenCode import retention budgets"
    );
    let db = open(path)?;
    let mut stmt = db.prepare(
        "SELECT id, time_created, json_extract(data, '$.role'), \
         CASE WHEN json_type(data, '$.providerID') = 'text' THEN json_extract(data, '$.providerID') END, \
         CASE WHEN json_type(data, '$.modelID') = 'text' THEN json_extract(data, '$.modelID') END \
         FROM message WHERE session_id = ?1 \
         AND CASE WHEN json_valid(data) THEN json_extract(data, '$.role') END IN ('user', 'assistant') \
         ORDER BY time_created DESC, id DESC LIMIT ?2",
    )?;
    let mut parts = db.prepare(
        "SELECT id FROM part WHERE message_id = ?1 AND session_id = ?2 \
         AND CASE WHEN json_valid(data) THEN json_extract(data, '$.type') = 'text' \
         AND COALESCE(json_extract(data, '$.synthetic'), 0) = 0 END ORDER BY id",
    )?;
    let mut chunk = db.prepare(
        "SELECT CASE WHEN json_valid(data) THEN CASE WHEN json_type(data, '$.text') = 'text' THEN CAST(json_extract(data, '$.text') AS BLOB) END END \
         FROM part WHERE id = ?1",
    )?;
    let mut rows = stmt.query(params![
        session_id,
        scan_limit
            .map(|n| n.min(i64::MAX as usize) as i64)
            .unwrap_or(-1)
    ])?;
    let mut result = ImportMessages {
        messages: Vec::new(),
        omitted: 0,
        provider_id: None,
        model_id: None,
    };
    let mut kept_bytes = 0usize;
    let mut tail_full = false;
    'messages: while let Some(row) = rows.next()? {
        let mut message = OpenCodeDbMessage {
            id: row.get(0)?,
            created_at: ms(row.get(1)?),
            role: row.get(2)?,
            provider_id: row.get(3)?,
            model_id: row.get(4)?,
            text: String::new(),
        };
        if message.provider_id.is_some() {
            result.provider_id = message.provider_id.clone();
        }
        if message.model_id.is_some() {
            result.model_id = message.model_id.clone();
        }
        let mut text = ImportText::new(max_block_bytes);
        let mut part_rows = parts.query(params![message.id, session_id])?;
        let mut has_part = false;
        while let Some(part) = part_rows.next()? {
            let id: String = part.get(0)?;
            // Whitespace-only parts were ignored by the original reader. A
            // bounded first pass avoids retaining them or their separators.
            let mut usable = false;
            scan_import_part(&mut chunk, &id, |s| {
                usable |= !s.trim().is_empty();
            })?;
            if !usable {
                continue;
            }
            if tail_full || result.messages.len() >= max_messages {
                tail_full = true;
                result.omitted += 1;
                continue 'messages;
            }
            if has_part {
                text.push("\n");
            }
            has_part = true;
            scan_import_part(&mut chunk, &id, |s| {
                text.push(s);
            })?;
        }
        let Some(text) = text.finish() else {
            continue;
        };
        if tail_full
            || result.messages.len() >= max_messages
            || (!result.messages.is_empty() && kept_bytes.saturating_add(text.len()) > max_bytes)
        {
            tail_full = true;
            result.omitted += 1;
            continue;
        }
        kept_bytes = kept_bytes.saturating_add(text.len());
        message.text = text;
        result.messages.push(message);
    }
    result.messages.reverse();
    Ok(result)
}

pub(super) fn scan_import_part(
    stmt: &mut rusqlite::Statement<'_>,
    id: &str,
    mut visit: impl FnMut(&str),
) -> Result<()> {
    stmt.query_row(params![id], |row| match row.get_ref(0)? {
        rusqlite::types::ValueRef::Null => Ok(Ok(())),
        rusqlite::types::ValueRef::Blob(bytes) => Ok(std::str::from_utf8(bytes).map(|text| {
            visit(text);
        })),
        value => Err(rusqlite::Error::InvalidColumnType(
            0,
            "text".into(),
            value.data_type(),
        )),
    })??;
    Ok(())
}

struct ImportText {
    prefix: String,
    bytes: usize,
    trimmed_bytes: usize,
    cap: usize,
}

impl ImportText {
    fn new(cap: usize) -> Self {
        Self {
            prefix: String::new(),
            bytes: 0,
            trimmed_bytes: 0,
            cap,
        }
    }

    fn push(&mut self, text: &str) {
        for ch in text.chars() {
            if self.bytes == 0 && ch.is_whitespace() {
                continue;
            }
            self.bytes = self.bytes.saturating_add(ch.len_utf8());
            if self.bytes <= self.cap {
                self.prefix.push(ch);
            }
            if !ch.is_whitespace() {
                self.trimmed_bytes = self.bytes;
            }
        }
    }

    fn finish(mut self) -> Option<String> {
        if self.trimmed_bytes == 0 {
            return None;
        }
        if self.trimmed_bytes <= self.cap {
            self.prefix.truncate(self.trimmed_bytes);
            return Some(self.prefix);
        }
        let suffix = format!(
            "\n[... {} bytes omitted from imported history]",
            self.trimmed_bytes - self.cap
        );
        let mut end = self.cap.saturating_sub(suffix.len()).min(self.prefix.len());
        while !self.prefix.is_char_boundary(end) {
            end -= 1;
        }
        self.prefix.truncate(end);
        self.prefix.push_str(&suffix);
        Some(self.prefix)
    }
}
