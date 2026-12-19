// Purpose: Resolve local and imported IDs, encoded short names and cached session titles.
// Invariants: Check exact file stems first, preserve short-name priority and rank matching metadata by update time.
// Outbound module/file tree:
// crates/jcode-base/src/session/lookup.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/resume_cache.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/lookup.rs
// ├── crates/jcode-base/src/recent_session_index/resume_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/crash.rs
// └── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
use super::{Session, session_exists, session_path};
use crate::id::extract_session_name;
use crate::storage;
use anyhow::Result;
use chrono::{DateTime, Utc};

fn normalize_resume_lookup_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn resume_title_matches(title: Option<&str>, normalized_query: &str) -> bool {
    if normalized_query.is_empty() {
        return false;
    }

    title
        .map(normalize_resume_lookup_text)
        .is_some_and(|title| title == normalized_query || title.contains(normalized_query))
}

/// Given a *bare* external provider id, return the id of a locally-imported
/// snapshot (`imported_<tool>_<id>`) if one already exists on disk.
///
/// External CLI sessions (OpenCode, Codex, Claude Code) are imported into the
/// jcode store under a stable `imported_<tool>_<provider_id>` stem. Resuming the
/// full imported id always works, but a *bare* provider id (e.g. the OpenCode
/// `ses_...` shown in the resume picker / reload handoff) previously only
/// resolved by re-importing from the external tool's own storage. Once the user
/// removed or reinstalled that tool, the re-import failed and resume hard-exited
/// with "No session found matching 'ses_...'" even though the imported snapshot
/// was still sitting in `~/.jcode/sessions` (issue #336).
///
/// Pi sessions are intentionally excluded: their imported id is a hash of the
/// session *path*, not the provider id, so there is no bare-id mapping.
fn resolve_imported_snapshot_id(provider_id: &str) -> Option<String> {
    // Don't double-prefix an id that is already an imported stem.
    if provider_id.starts_with("imported_") {
        return None;
    }

    [
        crate::import::imported_opencode_session_id(provider_id),
        crate::import::imported_codex_session_id(provider_id),
        crate::import::imported_claude_code_session_id(provider_id),
        crate::import::imported_cursor_session_id(provider_id),
    ]
    .into_iter()
    .find(|candidate| session_exists(candidate))
}

/// Find a session by ID, memorable name, generated title, or custom rename.
/// Existing exact snapshot IDs are resolved without reading their contents.
/// The authoritative session load still validates snapshots and replays journals.
/// Otherwise scan recent session snapshots for the newest matching name/title.
/// Returns the full session ID if found.
pub fn find_session_by_name_or_id(name_or_id: &str) -> Result<String> {
    // IDs are filename stems, never paths. Titles containing separators remain
    // searchable, but cannot escape the sessions directory via exact lookup.
    let is_stem = !name_or_id.is_empty()
        && name_or_id != "."
        && name_or_id != ".."
        && !name_or_id.contains(['/', '\\', '\0']);
    // Resolution is not validation. Reading a multi-MB snapshot here repeats
    // startup metadata reads and server restore, and can trigger client-side
    // backup recovery. Leave corruption detection to the authoritative load.
    if is_stem && session_path(name_or_id)?.is_file() {
        return Ok(name_or_id.to_string());
    }

    // A *bare* external provider id (e.g. an OpenCode `ses_...` or a Codex/Claude
    // session id) may already have a locally-imported snapshot stored under an
    // `imported_<tool>_<id>` stem. Resolve to that snapshot before falling back to
    // re-importing from the external tool's storage, which fails outright once the
    // user has removed/reinstalled that tool (issue #336).
    if let Some(imported_id) = is_stem
        .then(|| resolve_imported_snapshot_id(name_or_id))
        .flatten()
    {
        return Ok(imported_id);
    }

    // A full generated id (`session_<name>_<millis>_<hex>`) can never match a
    // short name or title, so the scan below (which parses every session file
    // on disk) is pure overhead. With thousands of sessions that scan took
    // ~15s and stalled reload handoffs for ids that only exist server-side.
    if crate::id::is_generated_session_id(name_or_id) {
        anyhow::bail!("No session found matching '{}'", name_or_id);
    }

    // Generated session filenames already contain their memorable name. Read
    // metadata only for matching candidates, rather than parsing every transcript
    // just to discover that its name does not match. Keep updated_at (including
    // journal metadata) authoritative when the same name has been reused.
    let sessions_dir = storage::jcode_dir()?.join("sessions");
    if sessions_dir.exists() {
        let mut newest: Option<(String, DateTime<Utc>)> = None;
        for entry in std::fs::read_dir(&sessions_dir)? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if extract_session_name(stem).is_none_or(|name| name != name_or_id) {
                continue;
            }
            if let Ok(session) = Session::load_startup_stub(stem).or_else(|_| Session::load(stem))
                && newest
                    .as_ref()
                    .is_none_or(|(_, updated)| session.updated_at > *updated)
            {
                newest = Some((stem.to_string(), session.updated_at));
            }
        }
        if let Some((id, _)) = newest {
            return Ok(id);
        }
    }

    find_session_by_metadata(name_or_id)
}

// Compatibility fallback for titles and legacy short names not encoded in IDs.
pub(super) fn find_session_by_metadata(name_or_id: &str) -> Result<String> {
    find_session_by_metadata_impl(name_or_id, true)
}

pub(super) fn find_session_by_metadata_impl(name_or_id: &str, use_cache: bool) -> Result<String> {
    // Otherwise, search for a session with matching short name or title.
    let sessions_dir = storage::jcode_dir()?.join("sessions");
    if !sessions_dir.exists() {
        anyhow::bail!("No sessions found");
    }

    let normalized_query = normalize_resume_lookup_text(name_or_id);
    let mut exact_matches: Vec<(String, chrono::DateTime<chrono::Utc>)> = Vec::new();
    let mut title_matches: Vec<(String, chrono::DateTime<chrono::Utc>)> = Vec::new();
    let mut cache = use_cache.then(super::resume_cache::Cache::load);

    for entry in std::fs::read_dir(&sessions_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.extension().map(|e| e == "json").unwrap_or(false) {
            continue;
        }

        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };

        let short_name_matches =
            extract_session_name(stem).is_some_and(|short| short == name_or_id);
        let (short_name, title, updated_at) =
            match cache.as_mut().and_then(|cache| cache.get(stem, &path)) {
                Some(entry) => (
                    entry.short_name.clone(),
                    entry.title.clone(),
                    entry.updated_at,
                ),
                None => {
                    let Ok(session) =
                        Session::load_startup_stub(stem).or_else(|_| Session::load(stem))
                    else {
                        continue;
                    };
                    (
                        session.short_name.clone(),
                        session.display_title().map(str::to_owned),
                        session.updated_at,
                    )
                }
            };
        if short_name_matches || short_name.as_deref() == Some(name_or_id) {
            exact_matches.push((stem.to_string(), updated_at));
        } else if resume_title_matches(title.as_deref(), &normalized_query) {
            title_matches.push((stem.to_string(), updated_at));
        }
    }

    if let Some(cache) = cache {
        cache.finish();
    }

    let matches = if exact_matches.is_empty() {
        &mut title_matches
    } else {
        &mut exact_matches
    };

    if matches.is_empty() {
        anyhow::bail!("No session found matching '{}'", name_or_id);
    }

    // Sort by updated_at descending and return the most recent match.
    matches.sort_by(|a, b| b.1.cmp(&a.1));
    Ok(matches[0].0.clone())
}
