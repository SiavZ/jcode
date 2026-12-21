// Purpose: Read and bootstrap the SQLite session index and backfill titles from visible prompts.
// Invariants: Index misses fall back to validated records. At most four workers scan metadata and their chunks are joined in input order.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/recent_index.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: rusqlite [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/recent_index.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/retention.rs
// └── crates/jcode-harness-api-server/src/translate_tests/session_list.rs

use super::*;

use rusqlite::{Connection, params};

#[derive(Clone, Debug)]
pub(super) struct RecentSessionIndexEntry {
    pub(super) session_id: String,
    working_dir: Option<String>,
    generated_title: Option<String>,
    custom_title: Option<String>,
    todo_title: Option<String>,
    saved: bool,
    save_label: Option<String>,
    updated_at_ms: i64,
    last_active_at_ms: Option<i64>,
}

impl From<&RecentSessionIndexEntry> for PersistedSessionMetadata {
    fn from(entry: &RecentSessionIndexEntry) -> Self {
        Self {
            working_dir: entry.working_dir.clone(),
            title: entry.generated_title.clone(),
            custom_title: entry.custom_title.clone(),
            todo_title: entry.todo_title.clone(),
            saved: entry.saved,
            save_label: entry.save_label.clone(),
            updated_at_ms: Some(entry.updated_at_ms),
            last_active_at_ms: entry.last_active_at_ms,
        }
    }
}

impl BridgeState {
    fn recent_session_index_path() -> Option<std::path::PathBuf> {
        Some(Self::jcode_home()?.join("session-metadata-v1.sqlite3"))
    }

    /// Name sessions recorded before first-prompt titles existed. Each
    /// session is derived once and cached in the shared index (an empty
    /// value marks "no usable prompt"). The work is time-boxed per request,
    /// newest first, so a large backlog is spread across list calls.
    pub(super) fn backfill_prompt_titles(
        ids: &BTreeSet<String>,
        indexed: &BTreeMap<String, RecentSessionIndexEntry>,
        metadata: &mut BTreeMap<String, PersistedSessionMetadata>,
    ) {
        const BUDGET: std::time::Duration = std::time::Duration::from_millis(300);
        let started = std::time::Instant::now();
        let mut pending: Vec<_> = ids
            .iter()
            .filter_map(|id| indexed.get(id))
            .filter(|entry| entry.generated_title.is_none())
            .collect();
        pending.sort_by_key(|entry| {
            std::cmp::Reverse(entry.last_active_at_ms.unwrap_or(entry.updated_at_ms))
        });
        for entry in pending {
            if started.elapsed() > BUDGET {
                break;
            }
            let id = &entry.session_id;
            let title = Self::first_prompt_title(id);
            // Empty marks "no usable prompt" so the record is not rescanned.
            if let Some(path) = Self::recent_session_index_path()
                && let Ok(connection) = Connection::open(path)
            {
                // Cache failure must not hide a title from this response.
                if let Err(error) = connection.execute(
                    "UPDATE recent_sessions SET generated_title = ?2
                     WHERE session_id = ?1 AND generated_title IS NULL",
                    params![id, title.as_deref().unwrap_or("")],
                ) {
                    eprintln!("harness API bridge: cannot cache session title: {error}");
                }
            }
            if let Some(title) = title
                && let Some(value) = metadata.get_mut(id)
            {
                value.title = Some(title);
            }
        }
    }

    /// Title derived from a session's first visible user prompt, matching the
    /// runtime's own fallback. Streams the record so only that prompt's text
    /// is materialized, then falls back to the append journal.
    fn first_prompt_title(session_id: &str) -> Option<String> {
        use serde::de::{IgnoredAny, SeqAccess, Visitor};

        #[derive(Deserialize)]
        struct LiteBlock {
            #[serde(rename = "type")]
            kind: String,
            #[serde(default)]
            text: Option<String>,
        }
        #[derive(Deserialize)]
        struct LiteMessage {
            role: String,
            #[serde(default)]
            display_role: Option<IgnoredAny>,
            #[serde(default)]
            content: Vec<LiteBlock>,
        }
        impl LiteMessage {
            fn title(&self) -> Option<String> {
                if self.role != "user" || self.display_role.is_some() {
                    return None;
                }
                let mut texts = self
                    .content
                    .iter()
                    .filter(|block| block.kind == "text")
                    .filter_map(|block| block.text.as_deref());
                let first = texts.next()?;
                if jcode_harness_api::transcript::history_role("user", first) != "user" {
                    return None;
                }
                std::iter::once(first)
                    .chain(texts)
                    .find_map(jcode_session_types::prompt_title)
            }
        }
        #[derive(Default)]
        struct FirstPrompt(Option<String>);
        impl<'de> Deserialize<'de> for FirstPrompt {
            fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
                struct Scan;
                impl<'de> Visitor<'de> for Scan {
                    type Value = FirstPrompt;
                    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                        f.write_str("a message list")
                    }
                    fn visit_seq<A: SeqAccess<'de>>(
                        self,
                        mut seq: A,
                    ) -> Result<FirstPrompt, A::Error> {
                        let mut found = None;
                        while found.is_none() {
                            match seq.next_element::<LiteMessage>()? {
                                Some(message) => found = message.title(),
                                None => return Ok(FirstPrompt(None)),
                            }
                        }
                        while seq.next_element::<IgnoredAny>()?.is_some() {}
                        Ok(FirstPrompt(found))
                    }
                }
                de.deserialize_seq(Scan)
            }
        }
        #[derive(Deserialize)]
        struct Record {
            #[serde(default)]
            messages: FirstPrompt,
        }
        #[derive(Deserialize)]
        struct JournalEntry {
            #[serde(default)]
            append_messages: FirstPrompt,
        }

        let path = Self::session_record_path(session_id)?;
        let Ok(file) = std::fs::File::open(&path) else {
            return None;
        };
        let mut de = serde_json::Deserializer::from_reader(std::io::BufReader::new(file));
        if let Ok(record) = Record::deserialize(&mut de)
            && let Some(title) = record.messages.0
        {
            return Some(title);
        }
        let journal = path.with_file_name(format!("{session_id}.journal.jsonl"));
        let Ok(file) = std::fs::File::open(journal) else {
            return None;
        };
        let reader = std::io::BufReader::new(file);
        std::io::BufRead::lines(reader)
            .map_while(Result::ok)
            .map(|line| serde_json::from_str::<JournalEntry>(&line))
            .filter_map(Result::ok)
            .find_map(|entry| entry.append_messages.0)
    }

    pub(super) fn recent_session_index_entries() -> Vec<RecentSessionIndexEntry> {
        let Some(path) = Self::recent_session_index_path() else {
            return Vec::new();
        };
        let Ok(connection) = Connection::open(path) else {
            return Vec::new();
        };
        if connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA synchronous=NORMAL;
                 CREATE TABLE IF NOT EXISTS recent_sessions (
                     session_id TEXT PRIMARY KEY NOT NULL,
                     working_dir TEXT,
                     generated_title TEXT,
                     custom_title TEXT,
                     todo_title TEXT,
                     updated_at_ms INTEGER NOT NULL,
                     last_active_at_ms INTEGER,
                     saved INTEGER NOT NULL DEFAULT 0,
                     save_label TEXT
                 );
                 CREATE INDEX IF NOT EXISTS recent_sessions_activity
                 ON recent_sessions(COALESCE(last_active_at_ms, updated_at_ms) DESC);",
            )
            .is_err()
        {
            return Vec::new();
        }
        // Both columns normally exist. The SELECT below decides whether the index is usable.
        for migration in [
            "ALTER TABLE recent_sessions ADD COLUMN saved INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE recent_sessions ADD COLUMN save_label TEXT",
        ] {
            if let Err(error) = connection.execute(migration, [])
                && !error.to_string().contains("duplicate column name")
            {
                eprintln!("harness API bridge: cannot migrate session index: {error}");
            }
        }
        let Ok(mut statement) = connection.prepare(
            "SELECT session_id, working_dir, generated_title, custom_title,
                    todo_title, saved, updated_at_ms, last_active_at_ms, save_label
             FROM recent_sessions
             ORDER BY COALESCE(last_active_at_ms, updated_at_ms) DESC
             LIMIT 500",
        ) else {
            return Vec::new();
        };
        statement
            .query_map([], |row| {
                Ok(RecentSessionIndexEntry {
                    session_id: row.get(0)?,
                    working_dir: row.get(1)?,
                    generated_title: row.get(2)?,
                    custom_title: row.get(3)?,
                    todo_title: row.get(4)?,
                    saved: row.get(5)?,
                    updated_at_ms: row.get(6)?,
                    last_active_at_ms: row.get(7)?,
                    save_label: row.get(8)?,
                })
            })
            .and_then(|rows| rows.collect())
            .unwrap_or_else(|_| Vec::new())
    }

    pub(super) fn saved_session_ids() -> BTreeSet<String> {
        let Some(path) = Self::recent_session_index_path() else {
            return BTreeSet::new();
        };
        let Ok(connection) = Connection::open(path) else {
            return BTreeSet::new();
        };
        let Ok(mut statement) =
            connection.prepare("SELECT session_id FROM recent_sessions WHERE saved != 0")
        else {
            return BTreeSet::new();
        };
        statement
            .query_map([], |row| row.get(0))
            .and_then(|rows| rows.collect())
            .unwrap_or_else(|_| BTreeSet::new())
    }

    fn write_bootstrap_recent_session_index(ids: &[(SystemTime, String)]) {
        let Some(path) = Self::recent_session_index_path() else {
            return;
        };
        let Ok(mut connection) = Connection::open(path) else {
            return;
        };
        let Ok(transaction) = connection.transaction() else {
            return;
        };
        for (modified, session_id) in ids.iter().take(500) {
            let metadata = Self::resolve_session_metadata(session_id)
                .unwrap_or_else(PersistedSessionMetadata::default);
            let updated_at_ms = modified
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
                .unwrap_or(0);
            if let Err(error) = transaction.execute(
                "INSERT INTO recent_sessions (
                     session_id, working_dir, generated_title, custom_title,
                     todo_title, updated_at_ms, last_active_at_ms, saved, save_label
                 ) VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?5, ?6, ?7)
                 ON CONFLICT(session_id) DO NOTHING",
                params![
                    session_id,
                    metadata.working_dir,
                    metadata.title,
                    metadata.custom_title,
                    updated_at_ms,
                    metadata.saved,
                    metadata.save_label,
                ],
            ) {
                eprintln!("harness API bridge: cannot index session: {error}");
            }
        }
        if let Err(error) = transaction.commit() {
            eprintln!("harness API bridge: cannot commit session index: {error}");
        }
    }

    pub(super) fn stored_session_ids(limit: Option<usize>) -> Vec<String> {
        let indexed = Self::recent_session_index_entries();
        if !indexed.is_empty() && limit.is_some_and(|limit| indexed.len() >= limit) {
            return indexed
                .into_iter()
                .take(limit.unwrap_or(usize::MAX))
                .map(|entry| entry.session_id)
                .collect();
        }
        let Some(home) = Self::jcode_home() else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(home.join("sessions")) else {
            return Vec::new();
        };
        let candidates: Vec<(String, std::path::PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let Ok(kind) = entry.file_type() else {
                    return None;
                };
                let path = entry.path();
                if !kind.is_file() || path.extension()?.to_str()? != "json" {
                    return None;
                }
                let id = path.file_stem()?.to_str()?.to_string();
                Self::session_record_path(&id)
                    .is_some()
                    .then_some((id, path))
            })
            .collect();
        if candidates.is_empty() {
            return Vec::new();
        }
        // `stat` is the dominant cost with 100k+ sessions. Match the TUI picker
        // by doing those independent filesystem calls concurrently rather than
        // serially blocking the API reply long enough for clients to time out.
        // Stat is I/O-bound, so a few threads capture the parallelism; one per
        // core only multiplied allocator arenas in this long-lived process.
        let workers = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .min(4)
            .min(candidates.len().max(1));
        let mut ids = session_timestamps(&candidates, workers, |path| {
            path.metadata()
                .and_then(|metadata| metadata.modified())
                .unwrap_or(UNIX_EPOCH)
        });
        ids.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
        Self::write_bootstrap_recent_session_index(&ids);
        if let Some(limit) = limit {
            ids.truncate(limit);
        }
        ids.into_iter().map(|(_, id)| id).collect()
    }
}

fn session_timestamps(
    candidates: &[(String, std::path::PathBuf)],
    workers: usize,
    modified: impl Fn(&std::path::Path) -> SystemTime + Sync,
) -> Vec<(SystemTime, String)> {
    let chunk_size = candidates.len().div_ceil(workers);
    let modified = &modified;
    std::thread::scope(|scope| {
        // Start every chunk before joining in input order.
        let handles: Vec<_> = candidates
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|(id, path)| (modified(path), id.clone()))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join())
            .filter_map(Result::ok)
            .flatten()
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn timestamp_workers_overlap_and_keep_chunk_order() {
        let candidates = [("a".into(), "first".into()), ("b".into(), "second".into())];
        let (started, receiver) = mpsc::channel();
        let receiver = Mutex::new(receiver);
        let rows = session_timestamps(&candidates, 2, |path| {
            if path == std::path::Path::new("first") {
                receiver
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
            } else {
                started.send(()).unwrap();
            }
            UNIX_EPOCH
        });
        assert_eq!(rows, [(UNIX_EPOCH, "a".into()), (UNIX_EPOCH, "b".into())]);
    }
}
