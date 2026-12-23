// Purpose: Open external OpenCode databases read-only, list sessions and supply test fixture builders.
// Invariants: Never silently ignore a committed WAL. Exclude child and archived sessions from the main listing.
// Outbound module/file tree:
// crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-base/src/opencode_db/retention.rs
// ├── crates/jcode-base/src/opencode_db_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: rusqlite [runtime]
// ├── external: serde_json [test]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-app-core/src/tool/session_search/opencode.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_02_tests.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/import/sqlite_resume_tests.rs
// ├── crates/jcode-base/src/import_sqlite_budget_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-base/src/opencode_db/retention.rs
// ├── crates/jcode-base/src/opencode_db/search_tests.rs
// ├── crates/jcode-base/src/opencode_db/wal_tests.rs
// ├── crates/jcode-base/src/opencode_db_tests.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/entry.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
//! Read-only reader for OpenCode's SQLite session store.
//!
//! OpenCode 1.17+ keeps sessions in `~/.local/share/opencode/opencode.db`
//! (tables `session`, `message`, `part`) instead of the legacy JSON files under
//! `storage/`. Every OpenCode reader in jcode (resume picker, import, session
//! search, onboarding detection) goes through this module so the SQL lives in
//! one place. The database is always opened read-only: it belongs to OpenCode
//! and may be in use (WAL mode) while we read it.

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, params};
use std::path::{Path, PathBuf};
use std::time::Duration;

mod messages;
mod retention;

pub use messages::{
    load_messages, load_search_messages, sessions_matching_terms, visit_search_parts,
};
pub(crate) use retention::load_import_messages;
pub use retention::load_preview_messages;
#[cfg(test)]
use retention::scan_import_part;

pub const DB_FILE_NAME: &str = "opencode.db";

#[derive(Debug, Clone, PartialEq)]
pub struct OpenCodeDbSession {
    pub id: String,
    pub title: Option<String>,
    pub directory: Option<String>,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub message_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenCodeDbMessage {
    pub id: String,
    /// "user" or "assistant".
    pub role: String,
    /// Concatenated non-synthetic `text` parts. May be empty (tool-only turns).
    pub text: String,
    pub created_at: Option<DateTime<Utc>>,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
}

/// Location of OpenCode's database. Honors `JCODE_HOME` sandboxing through
/// `user_home_path`, and `XDG_DATA_HOME` (OpenCode uses xdg-basedir) when not
/// sandboxed.
pub fn db_path() -> Option<PathBuf> {
    if jcode_env::var_os("JCODE_HOME").is_none()
        && let Some(xdg) = jcode_env::var_os("XDG_DATA_HOME")
        && Path::new(&xdg).is_absolute()
    {
        return Some(PathBuf::from(xdg).join("opencode").join(DB_FILE_NAME));
    }
    let Ok(path) = crate::storage::user_home_path(format!(".local/share/opencode/{DB_FILE_NAME}"))
    else {
        return None;
    };
    Some(path)
}

/// The database path, only if the file exists.
pub fn existing_db_path() -> Option<PathBuf> {
    db_path().filter(|path| path.is_file())
}

/// True when a resume target path points at an OpenCode database rather than
/// a legacy JSON session file.
pub fn is_db_path(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some(DB_FILE_NAME)
}

/// Open read-only without creating sidecars in the owner's directory. When a
/// WAL database lacks `-shm`, immutable reading is allowed only without a
/// nonempty WAL: immutable SQLite connections ignore committed WAL frames.
pub fn open(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if is_wal_without_shm(path) {
        let db = open_immutable(path, flags)?;
        db.busy_timeout(Duration::from_millis(500))?;
        return Ok(db);
    }
    // Opening is lazy; preparing a statement forces the first file access,
    // which is where a missing `-shm` surfaces as SQLITE_CANTOPEN.
    let db = match Connection::open_with_flags(path, flags).and_then(|db| {
        db.prepare("SELECT 1 FROM session LIMIT 0")?;
        Ok(db)
    }) {
        Ok(db) => db,
        Err(err) if is_cantopen(&err) && path.is_file() => open_immutable(path, flags)?,
        Err(err) => return Err(err.into()),
    };
    db.busy_timeout(Duration::from_millis(500))?;
    Ok(db)
}

fn open_immutable(path: &Path, flags: OpenFlags) -> Result<Connection> {
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    match std::fs::metadata(Path::new(&wal)) {
        Ok(metadata) if metadata.len() > 0 => anyhow::bail!(
            "Cannot safely read OpenCode database {}: nonempty WAL prevents immutable reading; \
             checkpoint the database with OpenCode before retrying",
            path.display()
        ),
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    let uri = format!("file:{}?mode=ro&immutable=1", uri_escape(path));
    Ok(Connection::open_with_flags(
        uri,
        flags | OpenFlags::SQLITE_OPEN_URI,
    )?)
}

/// A WAL-mode database (header bytes 18/19 == 2) without `-shm` must not be
/// opened normally: even a read-only connection can create the missing sidecar.
/// Missing SHM does not imply that WAL data has been checkpointed or no writer
/// is live. The immutable path separately rejects nonempty WAL files.
fn is_wal_without_shm(path: &Path) -> bool {
    use std::io::Read;
    let mut shm = path.as_os_str().to_owned();
    shm.push("-shm");
    if Path::new(&shm).exists() {
        return false;
    }
    let mut header = [0u8; 20];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok()
        && header[18] == 2
        && header[19] == 2
}

fn is_cantopen(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::CannotOpen
    )
}

fn uri_escape(path: &Path) -> String {
    let mut out = String::new();
    for ch in path.to_string_lossy().chars() {
        match ch {
            '%' => out.push_str("%25"),
            '?' => out.push_str("%3f"),
            '#' => out.push_str("%23"),
            _ => out.push(ch),
        }
    }
    out
}

fn ms(value: Option<i64>) -> Option<DateTime<Utc>> {
    value.and_then(DateTime::<Utc>::from_timestamp_millis)
}

const SESSION_COLUMNS: &str = "s.id, s.title, s.directory, \
     COALESCE(NULLIF(CASE WHEN json_valid(s.model) THEN CASE WHEN json_type(s.model, '$.providerID') = 'text' THEN json_extract(s.model, '$.providerID') END END, ''), \
       (SELECT NULLIF(json_extract(m.data, '$.providerID'), '') FROM message m \
        WHERE m.session_id = s.id AND CASE WHEN json_valid(m.data) THEN json_extract(m.data, '$.role') END IN ('user', 'assistant') \
          AND CASE WHEN json_valid(m.data) THEN json_type(m.data, '$.providerID') = 'text' AND json_extract(m.data, '$.providerID') != '' END \
        ORDER BY m.time_created ASC, m.id ASC LIMIT 1)), \
     COALESCE(NULLIF(CASE WHEN json_valid(s.model) THEN CASE WHEN json_type(s.model, '$.id') = 'text' THEN json_extract(s.model, '$.id') END END, ''), \
       (SELECT NULLIF(json_extract(m.data, '$.modelID'), '') FROM message m \
        WHERE m.session_id = s.id AND CASE WHEN json_valid(m.data) THEN json_extract(m.data, '$.role') END IN ('user', 'assistant') \
          AND CASE WHEN json_valid(m.data) THEN json_type(m.data, '$.modelID') = 'text' AND json_extract(m.data, '$.modelID') != '' END \
        ORDER BY m.time_created ASC, m.id ASC LIMIT 1)), \
     s.time_created, s.time_updated, \
     (SELECT COUNT(*) FROM message m WHERE m.session_id = s.id)";

fn session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<OpenCodeDbSession> {
    let created_at = ms(row.get(5)?).unwrap_or_else(Utc::now);
    Ok(OpenCodeDbSession {
        id: row.get(0)?,
        title: row
            .get::<_, Option<String>>(1)?
            .filter(|s| !s.trim().is_empty()),
        directory: row.get::<_, Option<String>>(2)?.filter(|s| !s.is_empty()),
        provider_id: row.get::<_, Option<String>>(3)?.filter(|s| !s.is_empty()),
        model_id: row.get::<_, Option<String>>(4)?.filter(|s| !s.is_empty()),
        created_at,
        updated_at: ms(row.get(6)?).unwrap_or(created_at),
        message_count: row.get::<_, i64>(7)?.max(0) as usize,
    })
}

/// Most recently updated top-level (non-subagent), non-archived sessions.
pub fn list_sessions(path: &Path, limit: usize) -> Result<Vec<OpenCodeDbSession>> {
    let db = open(path)?;
    let sql = format!(
        "SELECT {SESSION_COLUMNS} FROM session s \
         WHERE s.parent_id IS NULL AND s.time_archived IS NULL \
         ORDER BY s.time_updated DESC, s.id ASC LIMIT ?1"
    );
    let mut stmt = db.prepare(&sql)?;
    let rows = stmt
        .query_map(
            params![limit.min(i64::MAX as usize) as i64],
            session_from_row,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Identify database-owned IDs before legacy copies consume a search slot.
/// Includes archived and child sessions so a legacy copy cannot revive them.
pub fn session_ids_present(
    path: &Path,
    session_ids: &[String],
) -> Result<std::collections::HashSet<String>> {
    if session_ids.is_empty() {
        return Ok(std::collections::HashSet::new());
    }
    let db = open(path)?;
    let placeholders = std::iter::repeat_n("?", session_ids.len())
        .collect::<Vec<_>>()
        .join(",");
    let mut statement = db.prepare(&format!(
        "SELECT id FROM session WHERE id IN ({placeholders})"
    ))?;
    let rows = statement.query_map(rusqlite::params_from_iter(session_ids), |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Import-only retention result. Search and previews deliberately keep their
/// existing extraction policy.
pub(crate) struct ImportMessages {
    pub messages: Vec<OpenCodeDbMessage>,
    pub omitted: usize,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
}

/// The OpenCode database path, if it exists and contains `session_id`.
pub(crate) fn path_with_session(session_id: &str) -> Result<Option<PathBuf>> {
    let Some(db) = existing_db_path() else {
        return Ok(None);
    };
    Ok(load_session(&db, session_id)?.map(|_| db))
}

pub fn load_session(path: &Path, session_id: &str) -> Result<Option<OpenCodeDbSession>> {
    let db = open(path)?;
    let sql = format!("SELECT {SESSION_COLUMNS} FROM session s WHERE s.id = ?1");
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query_map(params![session_id], session_from_row)?;
    Ok(rows.next().transpose()?)
}

#[cfg(test)]
#[path = "opencode_db_tests.rs"]
mod tests;

/// Builders for OpenCode database fixtures in tests (real 1.18 column set).
#[cfg(any(test, feature = "test-support"))]
pub mod fixture {
    use rusqlite::{Connection, params};
    use std::path::Path;

    pub const SCHEMA: &str = "
CREATE TABLE `session` (
  `id` text PRIMARY KEY, `project_id` text NOT NULL, `workspace_id` text, `parent_id` text,
  `slug` text NOT NULL, `directory` text NOT NULL, `path` text, `title` text NOT NULL,
  `version` text NOT NULL, `share_url` text, `summary_additions` integer, `summary_deletions` integer,
  `summary_files` integer, `summary_diffs` text, `metadata` text, `cost` real DEFAULT 0 NOT NULL,
  `tokens_input` integer DEFAULT 0 NOT NULL, `tokens_output` integer DEFAULT 0 NOT NULL,
  `tokens_reasoning` integer DEFAULT 0 NOT NULL, `tokens_cache_read` integer DEFAULT 0 NOT NULL,
  `tokens_cache_write` integer DEFAULT 0 NOT NULL, `revert` text, `permission` text, `agent` text,
  `model` text, `time_created` integer NOT NULL, `time_updated` integer NOT NULL,
  `time_compacting` integer, `time_archived` integer);
CREATE INDEX `session_parent_idx` ON `session` (`parent_id`);
CREATE TABLE `message` (`id` text PRIMARY KEY, `session_id` text NOT NULL, `time_created` integer NOT NULL,
  `time_updated` integer NOT NULL, `data` text NOT NULL);
CREATE INDEX `message_session_time_created_id_idx` ON `message` (`session_id`,`time_created`,`id`);
CREATE TABLE `part` (`id` text PRIMARY KEY, `message_id` text NOT NULL, `session_id` text NOT NULL,
  `time_created` integer NOT NULL, `time_updated` integer NOT NULL, `data` text NOT NULL);
CREATE INDEX `part_message_id_id_idx` ON `part` (`message_id`,`id`);
CREATE INDEX `part_session_idx` ON `part` (`session_id`);
";

    pub struct Fixture(pub Connection);

    impl Fixture {
        pub fn create(path: &Path) -> Self {
            std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            let db = Connection::open(path).expect("create fixture db");
            db.execute_batch(SCHEMA).expect("schema");
            Self(db)
        }

        #[allow(clippy::too_many_arguments)]
        pub fn session(
            &self,
            id: &str,
            parent: Option<&str>,
            title: &str,
            dir: &str,
            provider: &str,
            model: &str,
            updated: i64,
            archived: Option<i64>,
        ) -> &Self {
            let model_json = serde_json::json!({"id": model, "providerID": provider}).to_string();
            self.0
                .execute(
                    "INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, model, time_created, time_updated, time_archived) \
                     VALUES (?1, 'proj', ?2, 'slug', ?3, ?4, '1.18.33', ?5, ?6, ?7, ?8)",
                    params![id, parent, dir, title, model_json, updated - 1000, updated, archived],
                )
                .expect("insert session");
            self
        }

        pub fn message(&self, session: &str, id: &str, role: &str, time: i64) -> &Self {
            let data = serde_json::json!({"role": role, "modelID": "m", "providerID": "p", "time": {"created": time}}).to_string();
            self.0
                .execute(
                    "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES (?1, ?2, ?3, ?3, ?4)",
                    params![id, session, time, data],
                )
                .expect("insert message");
            self
        }

        pub fn part(
            &self,
            session: &str,
            message: &str,
            id: &str,
            data: serde_json::Value,
        ) -> &Self {
            self.0
                .execute(
                    "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES (?1, ?2, ?3, 0, 0, ?4)",
                    params![id, message, session, data.to_string()],
                )
                .expect("insert part");
            self
        }

        pub fn text(&self, session: &str, message: &str, id: &str, text: &str) -> &Self {
            self.part(
                session,
                message,
                id,
                serde_json::json!({"type": "text", "text": text}),
            )
        }
    }

    /// Standard fixture: one top-level session with a user turn and an
    /// assistant turn (plus reasoning/tool/synthetic noise), one subagent child,
    /// one archived session, and an older second top-level session.
    pub fn standard(path: &Path) -> Fixture {
        let f = Fixture::create(path);
        f.session(
            "ses_main",
            None,
            "Main task",
            "/tmp/oc-main",
            "anthropic",
            "claude-x",
            3_000_000,
            None,
        )
        .session(
            "ses_child",
            Some("ses_main"),
            "Subagent",
            "/tmp/oc-main",
            "anthropic",
            "claude-x",
            4_000_000,
            None,
        )
        .session(
            "ses_arch",
            None,
            "Archived",
            "/tmp/oc-arch",
            "openai",
            "gpt",
            5_000_000,
            Some(5_000_001),
        )
        .session(
            "ses_old",
            None,
            "Older task",
            "/tmp/oc-old",
            "openai",
            "gpt-5",
            2_000_000,
            None,
        )
        .message("ses_main", "msg_a", "user", 100)
        .message("ses_main", "msg_b", "assistant", 200)
        .text("ses_main", "msg_a", "prt_a1", "hello opencode")
        .part(
            "ses_main",
            "msg_a",
            "prt_a2",
            serde_json::json!({"type": "text", "text": "SYNTHETIC", "synthetic": true}),
        )
        .part(
            "ses_main",
            "msg_b",
            "prt_b0",
            serde_json::json!({"type": "step-start"}),
        )
        .part(
            "ses_main",
            "msg_b",
            "prt_b1",
            serde_json::json!({"type": "reasoning", "text": "THINKING"}),
        )
        .part(
            "ses_main",
            "msg_b",
            "prt_b2",
            serde_json::json!({"type": "tool", "tool": "bash"}),
        )
        .text("ses_main", "msg_b", "prt_b3", "hi from assistant")
        .message("ses_old", "msg_o", "user", 50)
        .text("ses_old", "msg_o", "prt_o", "old prompt");
        f
    }
}
