// Purpose: Resolve native and external resume identifiers and reuse previously imported sessions.
// Invariants: Skip external scans for native IDs. A saved continuation remains authoritative on repeated resume.
// Outbound module/file tree:
// crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/import/claude.rs
// ├── crates/jcode-base/src/import/content_conversion.rs
// ├── crates/jcode-base/src/import/discovery.rs
// ├── crates/jcode-base/src/import/history.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/import/transcripts.rs
// ├── crates/jcode-base/src/import_sqlite_budget_tests.rs
// ├── crates/jcode-base/src/import_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/import.rs
// ├── crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-base/src/import/claude_tests.rs
// ├── crates/jcode-base/src/import/sqlite_resume_tests.rs
// ├── crates/jcode-base/src/import/takeover_tests.rs
// ├── crates/jcode-base/src/import/transcript_tests.rs
// ├── crates/jcode-base/src/import_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/opencode_db/wal_tests.rs
// ├── crates/jcode-base/src/opencode_db_tests.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
// ├── crates/jcode-base/tests/claude_import_integration.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_telemetry.rs
// ├── src/cli/dispatch/tests/server_lifecycle.rs
// └── src/cli/tui_launch/session_picker.rs
//! Import Claude Code sessions into jcode
//!
//! This module handles discovering, parsing, and converting Claude Code sessions
//! so they can be resumed within jcode.

use crate::message::{ContentBlock, Role};
use crate::opencode_db::path_with_session as opencode_db_with_session;
use crate::session::{Session, SessionStatus, StoredMessage};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
pub use jcode_import_core::repo_ranking;
use jcode_import_core::{
    ClaudeCodeContent, ClaudeCodeContentBlock, ClaudeCodeEntry, ClaudeCodeSessionInfo,
    SessionIndexEntry, SessionsIndex, claude_code_session_info_from_index,
    claude_text_from_content, claude_title_candidate, clean_optional_text, codex_title_candidate,
    collect_files_recursive, collect_recent_files_recursive, extract_external_text_from_json,
    extract_opencode_part_text, extract_text_from_json_value, ordered_claude_code_message_entries,
    parse_rfc3339_json, parse_rfc3339_string, resolve_claude_session_path, truncate_title,
    truncate_title_text,
};
pub use jcode_import_core::{
    cursor_cwd_from_transcript_path, cursor_session_id_from_path,
    extract_external_text_from_json as extract_external_text_from_json_value,
    imported_claude_code_session_id, imported_codex_session_id, imported_cursor_session_id,
    imported_opencode_session_id, imported_pi_session_id, is_cursor_subagent_transcript,
};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::path::PathBuf;

mod claude;
mod discovery;
mod history;
mod opencode;
mod transcripts;

#[cfg(all(test, target_os = "linux"))]
use claude::take_over_live_claude_session_with_timeout;
pub use claude::{import_session, import_session_from_file, take_over_live_claude_session};
#[cfg(test)]
use discovery::discover_projects;
use discovery::{find_session_file, json_line_has_message_role, load_claude_code_entries};
pub use discovery::{
    list_claude_code_sessions, list_claude_code_sessions_lazy, list_sessions_for_project,
};
use history::{
    IMPORT_BLOCK_MAX_TEXT_BYTES, IMPORT_HISTORY_MAX_MESSAGES, IMPORT_HISTORY_MAX_TEXT_BYTES,
    append_text_message, finalize_imported_session, finalize_imported_session_with_omissions,
};
#[cfg(test)]
use history::{normalize_imported_history, truncate_import_text};
use opencode::find_opencode_session_file;
pub use opencode::{
    import_opencode_db_session, import_opencode_session, import_opencode_session_from_path,
};
use transcripts::{find_codex_session_file, find_cursor_session_file};
pub use transcripts::{
    import_codex_session, import_codex_session_from_path, import_cursor_session,
    import_cursor_session_from_path, import_pi_session,
};

#[path = "import/content_conversion.rs"]
mod content_conversion;
use content_conversion::convert_content_blocks;

fn reuse_existing_imported_session(session_id: &str) -> bool {
    // An imported snapshot becomes a normal jcode continuation as soon as the
    // user resumes it. Never rewrite that snapshot merely because the external
    // transcript changed or because an older import contains structured blocks:
    // doing so can discard jcode-only turns and journal state. New imports are
    // normalized before their first save, while existing imports remain the
    // durable source of truth for subsequent resumes.
    Session::load(session_id).is_ok()
}

pub fn imported_session_id_for_target(
    target: &jcode_session_types::ResumeTarget,
) -> Option<String> {
    match target {
        jcode_session_types::ResumeTarget::JcodeSession { session_id } => Some(session_id.clone()),
        jcode_session_types::ResumeTarget::ClaudeCodeSession { session_id, .. } => {
            Some(imported_claude_code_session_id(session_id))
        }
        jcode_session_types::ResumeTarget::CodexSession { session_id, .. } => {
            Some(imported_codex_session_id(session_id))
        }
        jcode_session_types::ResumeTarget::PiSession { session_path } => {
            Some(imported_pi_session_id(session_path))
        }
        jcode_session_types::ResumeTarget::OpenCodeSession { session_id, .. } => {
            Some(imported_opencode_session_id(session_id))
        }
        jcode_session_types::ResumeTarget::CursorSession { session_id, .. } => {
            Some(imported_cursor_session_id(session_id))
        }
    }
}

pub fn resolve_resume_target_to_jcode(
    target: &jcode_session_types::ResumeTarget,
) -> Result<jcode_session_types::ResumeTarget> {
    use jcode_session_types::ResumeTarget;

    let prepare_start = std::time::Instant::now();
    let cache_hit;
    let source_label;
    let session_id = match target {
        ResumeTarget::JcodeSession { session_id } => {
            return Ok(ResumeTarget::JcodeSession {
                session_id: session_id.clone(),
            });
        }
        ResumeTarget::ClaudeCodeSession {
            session_id,
            session_path,
        } => {
            source_label = "claude-code";
            let imported_id = imported_claude_code_session_id(session_id);
            cache_hit = reuse_existing_imported_session(&imported_id);
            if !cache_hit {
                import_session_from_file(Path::new(session_path), session_id)?;
            }
            imported_id
        }
        ResumeTarget::CodexSession {
            session_id,
            session_path,
        } => {
            source_label = "codex";
            let imported_id = imported_codex_session_id(session_id);
            cache_hit = reuse_existing_imported_session(&imported_id);
            if !cache_hit {
                import_codex_session_from_path(Path::new(session_path), Some(session_id))?;
            }
            imported_id
        }
        ResumeTarget::PiSession { session_path } => {
            source_label = "pi";
            let imported_id = imported_pi_session_id(session_path);
            cache_hit = reuse_existing_imported_session(&imported_id);
            if !cache_hit {
                import_pi_session(session_path)?;
            }
            imported_id
        }
        ResumeTarget::OpenCodeSession {
            session_id,
            session_path,
        } => {
            source_label = "opencode";
            let imported_id = imported_opencode_session_id(session_id);
            cache_hit = reuse_existing_imported_session(&imported_id);
            if !cache_hit {
                import_opencode_session_from_path(Path::new(session_path), Some(session_id))?;
            }
            imported_id
        }
        ResumeTarget::CursorSession {
            session_id,
            session_path,
        } => {
            source_label = "cursor";
            let imported_id = imported_cursor_session_id(session_id);
            cache_hit = reuse_existing_imported_session(&imported_id);
            if !cache_hit {
                import_cursor_session_from_path(Path::new(session_path), Some(session_id))?;
            }
            imported_id
        }
    };

    crate::logging::info(&format!(
        "[TIMING] external_resume_prepare: source={source_label} cache_hit={cache_hit} elapsed_ms={}",
        prepare_start.elapsed().as_millis()
    ));

    Ok(ResumeTarget::JcodeSession { session_id })
}

pub fn import_external_resume_id(resume_id: &str) -> Result<Option<String>> {
    // Native jcode ids never live in external tool stores; skip their scans.
    if crate::id::is_generated_session_id(resume_id) {
        return Ok(None);
    }

    if let Ok(path) = find_codex_session_file(resume_id) {
        let session = import_codex_session_from_path(&path, Some(resume_id))?;
        return Ok(Some(session.id));
    }

    if let Ok(path) = find_session_file(resume_id) {
        let session = import_session_from_file(&path, resume_id)?;
        return Ok(Some(session.id));
    }

    // An unreadable opencode.db must not hide a match in the other stores, so
    // its error is only returned when nothing else matched.
    let opencode_db = opencode_db_with_session(resume_id).and_then(|db| match db {
        Some(db) => import_opencode_db_session(&db, resume_id).map(Some),
        None => Ok(None),
    });
    if let Ok(Some(session)) = &opencode_db {
        return Ok(Some(session.id.clone()));
    }

    if let Ok(path) = find_opencode_session_file(resume_id) {
        let session = import_opencode_session_from_path(&path, Some(resume_id))?;
        return Ok(Some(session.id));
    }

    if let Ok(path) = find_cursor_session_file(resume_id) {
        let session = import_cursor_session_from_path(&path, Some(resume_id))?;
        return Ok(Some(session.id));
    }

    let pi_path = Path::new(resume_id);
    if pi_path.try_exists()? {
        let target = jcode_session_types::ResumeTarget::PiSession {
            session_path: resume_id.to_owned(),
        };
        let resolved = resolve_resume_target_to_jcode(&target)?;
        return Ok(imported_session_id_for_target(&resolved));
    }

    opencode_db.map(|_| None)
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "import_sqlite_budget_tests.rs"]
mod sqlite_budget_tests;
